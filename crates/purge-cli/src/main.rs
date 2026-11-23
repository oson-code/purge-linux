//! purge-cli: Purge from the terminal, for scripts and the reminder timer.

use purge_core::delete::{delete_items, record};
use purge_core::fsutil::format_size;
use purge_core::i18n::tr;
use purge_core::model::{Category, Item};
use purge_core::scan::{collect, ScanContext};
use purge_core::store::{History, Settings, Trigger};
use purge_core::Env;

fn usage() -> ! {
    eprintln!(
        "purge-cli {}\n\nUsage:\n  purge-cli scan [caches|dev|large|apps|leftovers|tools|system|all] [--json]\n  purge-cli clean-safe [--dry-run] [--yes]\n  purge-cli uninstall <app name or id> [--yes]\n  purge-cli list-apps\n  purge-cli history\n  purge-cli notify-due",
        env!("CARGO_PKG_VERSION")
    );
    std::process::exit(64)
}

fn category(s: &str) -> Vec<Category> {
    match s {
        "caches" => vec![Category::AppCaches],
        "dev" => vec![Category::DevTools],
        "large" => vec![Category::LargeFiles],
        "apps" => vec![Category::Apps],
        "leftovers" => vec![Category::Leftovers],
        "tools" => vec![Category::CliTools],
        "system" => vec![Category::System],
        "all" | "" => vec![
            Category::AppCaches,
            Category::DevTools,
            Category::LargeFiles,
            Category::Apps,
            Category::Leftovers,
            Category::CliTools,
        ],
        _ => usage(),
    }
}

fn print_items(items: &[Item]) {
    let mut sorted: Vec<&Item> = items.iter().collect();
    sorted.sort_by(|a, b| b.size.cmp(&a.size));
    for i in sorted {
        println!(
            "{:>10}  {:<11}  {:<32}  {}",
            format_size(i.size),
            i.safety.title(),
            i.name,
            i.detail
        );
    }
}

fn confirm(q: &str) -> bool {
    eprint!("{q} [y/N] ");
    let mut s = String::new();
    std::io::stdin().read_line(&mut s).ok();
    matches!(s.trim(), "y" | "Y" | "yes")
}

fn main() {
    purge_core::i18n::init(&purge_core::i18n::default_locale_dir());
    let env = Env::current();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    let ctx = ScanContext::load(&env);
    match args.first().map(String::as_str) {
        Some("scan") => {
            let what = args
                .get(1)
                .filter(|a| !a.starts_with("--"))
                .cloned()
                .unwrap_or_default();
            let mut all = vec![];
            for c in category(&what) {
                all.extend(collect(c, &ctx));
            }
            if has("--json") {
                println!("{}", serde_json::to_string_pretty(&all).unwrap());
            } else {
                print_items(&all);
                let safe: u64 = all
                    .iter()
                    .filter(|i| i.counts_as_safe_cleanup())
                    .map(|i| i.size)
                    .sum();
                println!("\n{} {}", tr("Safe to Clean:"), format_size(safe));
            }
        }
        Some("clean-safe") => {
            let mut items = collect(Category::AppCaches, &ctx);
            items.extend(collect(Category::DevTools, &ctx));
            items.retain(|i| i.counts_as_safe_cleanup());
            let total: u64 = items.iter().map(|i| i.size).sum();
            print_items(&items);
            println!("\n{} {}", tr("Total:"), format_size(total));
            if has("--dry-run") || items.is_empty() {
                return;
            }
            if !has("--yes") && !confirm(&tr("Move these items to the Trash?")) {
                return;
            }
            let r = delete_items(&items, Trigger::SafeItems, &env, &|_, _, _| {});
            record(&env, &r);
            println!("{} {}", tr("Freed:"), format_size(r.freed()));
            for s in r.skipped() {
                println!("  {} — {:?}", s.name, s.outcome);
            }
        }
        Some("list-apps") => {
            for a in purge_core::scan::apps::discover(&env, &ctx.settings.app_folders) {
                println!(
                    "{:>10}  {:<12}  {}  ({})",
                    format_size(a.size),
                    a.kind_label(),
                    a.name,
                    a.id
                );
            }
        }
        Some("uninstall") => {
            let q = args
                .get(1)
                .cloned()
                .unwrap_or_else(|| usage())
                .to_lowercase();
            let apps = purge_core::scan::apps::discover(&env, &ctx.settings.app_folders);
            let Some(app) = apps.iter().find(|a| {
                a.id.to_lowercase() == q
                    || a.name.to_lowercase() == q
                    || a.id.trim_end_matches(".desktop").to_lowercase() == q
            }) else {
                eprintln!("{}", tr("No installed app by that name."));
                std::process::exit(1)
            };
            let plan: Vec<Item> = purge_core::scan::apps::uninstall_plan(&env, app, &apps)
                .into_iter()
                .filter(|i| i.preselected)
                .collect();
            print_items(&plan);
            if !has("--yes") && !confirm(&tr("Uninstall it and move these leftovers to the Trash?"))
            {
                return;
            }
            if !purge_core::scan::apps::quit_app(app) {
                eprintln!("{}", tr("The app didn't quit, so it was left installed."));
                std::process::exit(1)
            }
            let r = delete_items(&plan, Trigger::Uninstall, &env, &|_, _, n| {
                eprintln!("… {n}")
            });
            record(&env, &r);
            println!("{} {}", tr("Freed:"), format_size(r.freed()));
        }
        Some("history") => {
            for e in History::load(&env).entries {
                let date = chrono::DateTime::from_timestamp(e.date, 0)
                    .map(|d| {
                        d.with_timezone(&chrono::Local)
                            .format("%Y-%m-%d %H:%M")
                            .to_string()
                    })
                    .unwrap_or_default();
                println!(
                    "{date}  {:<18}  {:>10}  {} items",
                    e.trigger.title(),
                    format_size(e.freed),
                    e.lines.len()
                );
            }
        }
        Some("notify-due") => {
            let s = Settings::load(&env);
            if purge_core::schedule::is_due(&s, purge_core::fsutil::now()) {
                let _ = purge_core::process::run_ok(
                    &[
                        "notify-send",
                        "--app-name=Purge",
                        "--icon=io.github.PurgeLinux",
                        &tr("A clean is due"),
                        &tr("Open Purge and it will move the safe items to the Trash."),
                    ],
                    10,
                );
            }
        }
        // Maintainer tools for signed releases.
        Some("keygen") => {
            let mut seed = [0u8; 32];
            let mut f = std::fs::File::open("/dev/urandom").expect("urandom");
            std::io::Read::read_exact(&mut f, &mut seed).expect("random bytes");
            let sk = ed25519_dalek::SigningKey::from_bytes(&seed);
            println!("secret: {}", hex::encode(seed));
            println!("public: {}", hex::encode(sk.verifying_key().to_bytes()));
        }
        Some("sign") => {
            use ed25519_dalek::Signer;
            let (Some(key), Some(file)) = (args.get(1), args.get(2)) else {
                usage()
            };
            let seed: [u8; 32] =
                hex::decode(std::fs::read_to_string(key).expect("key file").trim())
                    .expect("hex key")
                    .try_into()
                    .expect("32-byte key");
            let data = std::fs::read(file).expect("file to sign");
            println!(
                "{}",
                hex::encode(
                    ed25519_dalek::SigningKey::from_bytes(&seed)
                        .sign(&data)
                        .to_bytes()
                )
            );
        }
        Some(_) | None => usage(),
    }
}
