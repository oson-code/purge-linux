//! GNOME Shell search provider: "Scan for junk", "Clean safe junk" and
//! "Uninstall <app>" from the Activities search, the way Spotlight and
//! Shortcuts offer them on the Mac.

use crate::state::state;
use gtk::gio;
use gtk::glib::{self, prelude::*, Variant, VariantDict, VariantTy};
use purge_core::i18n::{fill, tr};

const XML: &str = r#"<node>
  <interface name="org.gnome.Shell.SearchProvider2">
    <method name="GetInitialResultSet"><arg type="as" name="terms" direction="in"/><arg type="as" name="results" direction="out"/></method>
    <method name="GetSubsearchResultSet"><arg type="as" name="previous_results" direction="in"/><arg type="as" name="terms" direction="in"/><arg type="as" name="results" direction="out"/></method>
    <method name="GetResultMetas"><arg type="as" name="identifiers" direction="in"/><arg type="aa{sv}" name="metas" direction="out"/></method>
    <method name="ActivateResult"><arg type="s" name="identifier" direction="in"/><arg type="as" name="terms" direction="in"/><arg type="u" name="timestamp" direction="in"/></method>
    <method name="LaunchSearch"><arg type="as" name="terms" direction="in"/><arg type="u" name="timestamp" direction="in"/></method>
  </interface>
</node>"#;

pub const PATH: &str = "/io/github/PurgeLinux/SearchProvider";

fn results(terms: &[String]) -> Vec<String> {
    let q = terms.join(" ").to_lowercase();
    let mut out = vec![];
    let words = [
        "purge", "clean", "junk", "cache", "free", "space", "scan", "disk",
    ];
    if words.iter().any(|w| q.contains(w) || w.starts_with(&q)) && q.len() >= 3 {
        out.push("scan".to_string());
        out.push("clean".to_string());
    }
    let un = tr("uninstall").to_lowercase();
    let rest = q
        .strip_prefix(&un)
        .or_else(|| q.strip_prefix("uninstall"))
        .or_else(|| q.strip_prefix("remove"))
        .map(|s| s.trim().to_string());
    if let Some(rest) = rest.filter(|r| r.len() >= 2) {
        for a in purge_core::scan::apps::registry()
            .iter()
            .filter(|a| a.name.to_lowercase().contains(&rest))
            .take(5)
        {
            out.push(format!("uninstall:{}", a.id));
        }
    }
    out
}

fn meta(id: &str) -> Variant {
    let d = VariantDict::new(None);
    d.insert("id", id);
    let (name, desc, icon) = if id == "scan" {
        (
            tr("Scan for Junk"),
            tr("Purge looks through caches, developer tools and large files"),
            purge_core::integration::APP_ID.to_string(),
        )
    } else if id == "clean" {
        (
            tr("Clean Safe Junk"),
            tr("Move every Safe to Clean item to the Trash"),
            "user-trash-symbolic".to_string(),
        )
    } else if let Some(app_id) = id.strip_prefix("uninstall:") {
        let app = purge_core::scan::apps::registry()
            .into_iter()
            .find(|a| a.id == app_id);
        let name = app.as_ref().map(|a| a.name.clone()).unwrap_or_default();
        (
            fill(&tr("Uninstall {app}"), &[("app", &name)]),
            tr("Remove the app and its leftovers with Purge"),
            app.and_then(|a| a.icon)
                .unwrap_or_else(|| "application-x-executable".into()),
        )
    } else {
        (id.to_string(), String::new(), String::new())
    };
    d.insert("name", name);
    d.insert("description", desc);
    d.insert("gicon", icon);
    d.end()
}

pub fn register(conn: &gio::DBusConnection) {
    let Ok(node) = gio::DBusNodeInfo::for_xml(XML) else {
        return;
    };
    let Some(iface) = node.lookup_interface("org.gnome.Shell.SearchProvider2") else {
        return;
    };
    let r = conn
        .register_object(PATH, &iface)
        .method_call(|_, _, _, _, method, params, inv| match method {
            "GetInitialResultSet" => {
                let (terms,): (Vec<String>,) = params.get().unwrap_or_default();
                inv.return_value(Some(&(results(&terms),).to_variant()));
            }
            "GetSubsearchResultSet" => {
                let (_, terms): (Vec<String>, Vec<String>) = params.get().unwrap_or_default();
                inv.return_value(Some(&(results(&terms),).to_variant()));
            }
            "GetResultMetas" => {
                let (ids,): (Vec<String>,) = params.get().unwrap_or_default();
                let arr = Variant::array_from_iter_with_type(
                    VariantTy::VARDICT,
                    ids.iter().map(|i| meta(i)),
                );
                inv.return_value(Some(&Variant::tuple_from_iter([arr])));
            }
            "ActivateResult" => {
                let (id, _, _): (String, Vec<String>, u32) = params.get().unwrap_or_default();
                activate(&id);
                inv.return_value(None);
            }
            "LaunchSearch" => {
                crate::present();
                inv.return_value(None);
            }
            _ => {
                inv.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", "unknown method")
            }
        })
        .build();
    if let Err(e) = r {
        eprintln!("search provider: {e}");
    }
}

fn activate(id: &str) {
    crate::present();
    let st = state();
    match id {
        "scan" => st.scan_everything(),
        "clean" => {
            glib::idle_add_local_once(crate::views::overview::clean_safe_items);
        }
        other => {
            if other.starts_with("uninstall:") {
                crate::views::uninstaller::uninstall_ids(vec![format!(
                    "app:{}",
                    other.trim_start_matches("uninstall:")
                )]);
            }
        }
    }
}
