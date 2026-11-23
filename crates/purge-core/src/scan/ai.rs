//! Local AI models, one row per model, from the stores Purge knows: Ollama,
//! the Hugging Face Hub cache, LM Studio, GPT4All, Jan, Whisper and PyTorch
//! Hub, plus large weight files no known store claims. Models always go to the
//! Trash and are never part of Clean Safe Items or a scheduled clean.

use super::{ScanContext, Sink};
use crate::env::Env;
use crate::fsutil::{child_dirs, children, disk_size, file_name, is_real_dir, is_real_file};
use crate::i18n::tr;
use crate::model::{Category, FileKind, Item, Rule};
use crate::safety::{refuse_links, GateContext, Refusal, SafetyLevel};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const WEIGHT_EXTS: &[&str] = &[
    "gguf",
    "ggml",
    "safetensors",
    "bin",
    "pt",
    "pth",
    "ckpt",
    "onnx",
    "tflite",
];

fn env_var(env: &Env, k: &str) -> Option<String> {
    if env.sandboxed {
        return None;
    }
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

/// Ollama's model folder. `OLLAMA_MODELS` naming `/`, home or above is ignored.
pub fn ollama_root(env: &Env) -> PathBuf {
    if let Some(v) = env_var(env, "OLLAMA_MODELS") {
        let p = PathBuf::from(v);
        if p.is_absolute() && !env.home.starts_with(&p) {
            return p;
        }
    }
    env.h(".ollama/models")
}

pub fn hf_hub(env: &Env) -> PathBuf {
    if let Some(v) = env_var(env, "HF_HUB_CACHE") {
        return PathBuf::from(v);
    }
    if let Some(v) = env_var(env, "HF_HOME") {
        return PathBuf::from(v).join("hub");
    }
    env.cache.join("huggingface/hub")
}

pub fn store_roots(env: &Env) -> Vec<(&'static str, PathBuf)> {
    vec![
        ("ollama", ollama_root(env)),
        ("huggingface", hf_hub(env)),
        ("lmstudio", env.h(".lmstudio/models")),
        ("lmstudio", env.cache.join("lm-studio/models")),
        ("gpt4all", env.data.join("nomic.ai/GPT4All")),
        ("jan", env.h("jan/models")),
        ("whisper", env.cache.join("whisper")),
        ("torch", env.cache.join("torch/hub")),
    ]
}

fn store_title(store: &str) -> &'static str {
    match store {
        "ollama" => "Ollama",
        "huggingface" => "Hugging Face",
        "lmstudio" => "LM Studio",
        "gpt4all" => "GPT4All",
        "jan" => "Jan",
        "whisper" => "Whisper",
        "torch" => "PyTorch Hub",
        _ => "",
    }
}

fn model_item(env: &Env, store: &str, name: String, paths: Vec<PathBuf>, size: u64) -> Item {
    let mut it = Item::new(
        paths[0].clone(),
        name,
        Category::LargeFiles,
        Rule::AiModel {
            store: store.to_string(),
        },
    )
    .with_safety(SafetyLevel::CheckFirst)
    .section(tr("AI Models"))
    .icon(if store == "ollama" {
        "brand:ollama".into()
    } else if store == "huggingface" {
        "brand:huggingface".into()
    } else {
        FileKind::AiModel.icon().to_string()
    })
    .detail(if store.is_empty() {
        env.display(paths[0].parent().unwrap_or(&paths[0]))
    } else {
        store_title(store).to_string()
    });
    it.paths = paths;
    it.size = size;
    it.file_kind = Some(FileKind::AiModel);
    it.preselected = false;
    it.modified = it
        .paths
        .iter()
        .filter_map(|p| crate::fsutil::mtime(p))
        .max();
    it.accessed = it.modified;
    if store == "jan" || store == "gpt4all" {
        it.note = Some(tr("The app may still list this model as installed."));
    }
    it
}

/// Ollama manifests: (manifest file, model name, blob digests).
pub fn ollama_manifests(root: &Path) -> Vec<(PathBuf, String, Vec<String>)> {
    let mut out = vec![];
    let manifests = root.join("manifests");
    for e in walkdir::WalkDir::new(&manifests)
        .follow_links(false)
        .into_iter()
        .flatten()
    {
        if !e.file_type().is_file() {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(e.path()) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let mut digests = vec![];
        if let Some(d) = v.pointer("/config/digest").and_then(|d| d.as_str()) {
            digests.push(d.to_string());
        }
        for l in v
            .get("layers")
            .and_then(|l| l.as_array())
            .into_iter()
            .flatten()
        {
            if let Some(d) = l.get("digest").and_then(|d| d.as_str()) {
                digests.push(d.to_string());
            }
        }
        let rel: Vec<String> = e
            .path()
            .strip_prefix(&manifests)
            .ok()
            .map(|r| {
                r.components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        // registry/namespace/model/tag
        let name = match rel.as_slice() {
            [_, ns, model, tag] if ns == "library" => format!("{model}:{tag}"),
            [_, ns, model, tag] => format!("{ns}/{model}:{tag}"),
            _ => rel.join("/"),
        };
        out.push((e.path().to_path_buf(), name, digests));
    }
    out
}

pub fn blob_path(root: &Path, digest: &str) -> Option<PathBuf> {
    let hex = digest.strip_prefix("sha256:")?;
    hex.chars()
        .all(|c| c.is_ascii_hexdigit())
        .then(|| root.join("blobs").join(format!("sha256-{hex}")))
}

fn ollama_items(env: &Env) -> Vec<Item> {
    let root = ollama_root(env);
    let manifests = ollama_manifests(&root);
    let mut count: HashMap<String, usize> = HashMap::new();
    for (_, _, ds) in &manifests {
        for d in ds.iter().collect::<HashSet<_>>() {
            *count.entry(d.clone()).or_default() += 1;
        }
    }
    manifests
        .into_iter()
        .map(|(m, name, ds)| {
            let mut paths = vec![m];
            let mut size = 0;
            for d in ds.iter().collect::<HashSet<_>>() {
                if count.get(d) == Some(&1) {
                    if let Some(b) = blob_path(&root, d).filter(|b| is_real_file(b)) {
                        size += disk_size(&b);
                        paths.push(b);
                    }
                }
            }
            model_item(env, "ollama", name, paths, size)
        })
        .filter(|i| i.size > 0)
        .collect()
}

fn dir_models(env: &Env, store: &'static str, root: &Path, depth: usize) -> Vec<Item> {
    let mut level = vec![root.to_path_buf()];
    for _ in 0..depth {
        level = level.iter().flat_map(|d| child_dirs(d)).collect();
    }
    level
        .into_iter()
        .filter(|d| !file_name(d).starts_with('.'))
        .map(|d| {
            let rel = d
                .strip_prefix(root)
                .map(|r| r.display().to_string())
                .unwrap_or_default();
            let size = disk_size(&d);
            model_item(env, store, rel, vec![d], size)
        })
        .collect()
}

fn file_models(env: &Env, store: &'static str, root: &Path) -> Vec<Item> {
    children(root)
        .into_iter()
        .filter(|p| {
            is_real_file(p)
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| WEIGHT_EXTS.contains(&e))
        })
        .map(|p| {
            let size = disk_size(&p);
            model_item(env, store, file_name(&p), vec![p], size)
        })
        .collect()
}

fn hf_items(env: &Env) -> Vec<Item> {
    let root = hf_hub(env);
    child_dirs(&root)
        .into_iter()
        .filter_map(|d| {
            let n = file_name(&d);
            let (prefix, rest) = n.split_once("--")?;
            if !["models", "datasets", "spaces"].contains(&prefix) {
                return None;
            }
            let mut name = rest.replace("--", "/");
            if prefix == "datasets" {
                name = format!("{name} ({})", tr("dataset"));
            }
            let size = disk_size(&d);
            Some(model_item(env, "huggingface", name, vec![d], size))
        })
        .collect()
}

fn unknown_weights(env: &Env, known: &[PathBuf]) -> Vec<Item> {
    let mut by_dir: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    for base in [env.cache.clone(), env.data.clone()] {
        for e in walkdir::WalkDir::new(&base)
            .max_depth(6)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| {
                !known.iter().any(|k| e.path().starts_with(k))
                    && e.file_name() != "Trash"
                    && e.file_name() != "Steam"
                    && e.file_name() != "flatpak"
            })
            .flatten()
        {
            if !e.file_type().is_file() {
                continue;
            }
            let ext_ok = e
                .path()
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| WEIGHT_EXTS.contains(&x) && x != "bin");
            if !ext_ok || e.metadata().map(|m| m.len()).unwrap_or(0) < 100_000_000 {
                continue;
            }
            by_dir
                .entry(e.path().parent().unwrap().to_path_buf())
                .or_default()
                .push(e.path().to_path_buf());
        }
    }
    by_dir
        .into_iter()
        .map(|(dir, files)| {
            let size = files.iter().map(|f| disk_size(f)).sum();
            let mut it = model_item(env, "", file_name(&dir), files, size);
            it.rule = Rule::AiModel {
                store: "weights".into(),
            };
            it
        })
        .collect()
}

pub fn scan(ctx: &ScanContext, sink: Sink) {
    let env = &ctx.env;
    let mut items = ollama_items(env);
    items.extend(hf_items(env));
    items.extend(dir_models(env, "lmstudio", &env.h(".lmstudio/models"), 2));
    items.extend(dir_models(
        env,
        "lmstudio",
        &env.cache.join("lm-studio/models"),
        2,
    ));
    items.extend(file_models(
        env,
        "gpt4all",
        &env.data.join("nomic.ai/GPT4All"),
    ));
    items.extend(dir_models(env, "jan", &env.h("jan/models"), 1));
    items.extend(file_models(env, "whisper", &env.cache.join("whisper")));
    items.extend(file_models(
        env,
        "torch",
        &env.cache.join("torch/hub/checkpoints"),
    ));
    let known: Vec<PathBuf> = store_roots(env).into_iter().map(|(_, p)| p).collect();
    items.extend(unknown_weights(env, &known));
    for i in items {
        if i.size >= 1_000_000 && !i.paths.iter().any(|p| ctx.excluded(p)) {
            sink(i);
        }
    }
}

pub fn recheck(store: &str, path: &Path, ctx: &GateContext) -> Result<(), Refusal> {
    let env = &ctx.env;
    if store == "weights" {
        let ok = [&env.cache, &env.data].iter().any(|b| path.starts_with(b))
            && is_real_file(path)
            && path
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| WEIGHT_EXTS.contains(&x));
        if !ok {
            return Err(Refusal::NotRecognized);
        }
        refuse_links(path, &env.home)?;
    } else {
        let root = store_roots(env)
            .into_iter()
            .filter(|(s, _)| *s == store)
            .map(|(_, p)| p)
            .find(|r| path.starts_with(r))
            .ok_or(Refusal::NotRecognized)?;
        if store == "ollama" {
            let rel = path
                .strip_prefix(&root)
                .map_err(|_| Refusal::NotRecognized)?;
            let first = rel
                .components()
                .next()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .unwrap_or_default();
            let ok = (first == "manifests" && is_real_file(path))
                || (first == "blobs"
                    && file_name(path).starts_with("sha256-")
                    && is_real_file(path));
            if !ok {
                return Err(Refusal::NotRecognized);
            }
        }
        if path == root || !(is_real_file(path) || is_real_dir(path)) {
            return Err(Refusal::NotRecognized);
        }
        refuse_links(path, &root)?;
        if crate::fsutil::is_link(&root) {
            return Err(Refusal::Link(root));
        }
    }
    if !ctx.in_use.readable || ctx.in_use.touches(path) {
        return Err(Refusal::InUse);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ollama_counts_only_unshared_blobs() {
        let t = tempfile::tempdir().unwrap();
        let env = Env::sandbox(t.path().to_path_buf());
        let root = env.h(".ollama/models");
        let man = root.join("manifests/registry.ollama.ai/library");
        std::fs::create_dir_all(man.join("llama")).unwrap();
        std::fs::create_dir_all(man.join("mistral")).unwrap();
        std::fs::create_dir_all(root.join("blobs")).unwrap();
        let (a, b, shared) = ("a".repeat(64), "b".repeat(64), "c".repeat(64));
        for d in [&a, &b, &shared] {
            std::fs::write(root.join(format!("blobs/sha256-{d}")), vec![0u8; 2_000_000]).unwrap();
        }
        std::fs::write(man.join("llama/latest"), format!(r#"{{"config":{{"digest":"sha256:{shared}"}},"layers":[{{"digest":"sha256:{a}"}}]}}"#)).unwrap();
        std::fs::write(man.join("mistral/7b"), format!(r#"{{"config":{{"digest":"sha256:{shared}"}},"layers":[{{"digest":"sha256:{b}"}}]}}"#)).unwrap();
        let items = ollama_items(&env);
        assert_eq!(items.len(), 2);
        let llama = items.iter().find(|i| i.name == "llama:latest").unwrap();
        assert_eq!(llama.paths.len(), 2);
        assert!(!llama.paths.iter().any(|p| file_name(p).contains(&shared)));
        let g = GateContext {
            env: env.clone(),
            excluded: vec![],
            added_folders: vec![],
            app_folders: vec![],
            in_use: crate::process::InUse {
                paths: vec![],
                readable: true,
            },
        };
        for p in &llama.paths {
            assert!(recheck("ollama", p, &g).is_ok());
        }
        assert!(recheck("ollama", &root.join("id_ed25519"), &g).is_err());
    }
}
