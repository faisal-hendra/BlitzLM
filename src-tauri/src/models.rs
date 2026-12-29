use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::gguf;

fn is_mmproj(name: &str) -> bool {
    name.to_lowercase().contains("mmproj")
}

fn is_draft(name: &str) -> bool {
    let n = name.to_lowercase();
    n.contains("draft") || n.contains("dflash") || n.contains("-mtp") || n.contains("_mtp")
}

/// "model-00001-of-00003" -> "model"; "model-Q4_K_M" -> "model-Q4_K_M"
fn split_base_key(file_name: &str) -> String {
    let stem = Path::new(file_name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| file_name.to_string());
    if let Some(pos) = stem.find("-of-") {
        let left = &stem[..pos];
        let trimmed = left.trim_end_matches(|c: char| c.is_ascii_digit());
        return trimmed.trim_end_matches('-').to_string();
    }
    stem
}

pub fn collect_gguf(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_gguf(&p, out);
        } else if p
            .extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("gguf"))
        {
            out.push(p);
        }
    }
}

fn quant_label(file_name: &str) -> String {
    let upper = file_name.to_uppercase();
    for tok in [
        "PQ2_0", "PTQ1_0", "Q2_0", "Q3_K_M", "Q3_K_S", "Q4_K_M", "Q4_K_S", "Q4_0", "Q5_K_M",
        "Q5_K_S", "Q5_0", "Q6_K", "Q8_0", "Q2_K", "IQ4_XS", "IQ4_NL", "BF16", "F16", "F32",
    ] {
        if upper.contains(tok) {
            return tok.to_string();
        }
    }
    "GGUF".to_string()
}

fn common_prefix_len(a: &str, b: &str) -> usize {
    a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count()
}

fn pick_mmproj(model: &str, candidates: &[&PathBuf]) -> Option<PathBuf> {
    let score = |p: &PathBuf| {
        let key = split_base_key(&p.file_name().unwrap_or_default().to_string_lossy());
        common_prefix_len(model, key.split("-mmproj").next().unwrap_or(&key))
    };
    candidates
        .iter()
        .rev()
        .copied()
        .filter(|p| score(p) > 0)
        .max_by_key(|p| score(p))
        .or_else(|| match candidates {
            [only] => Some(*only),
            _ => None,
        })
        .cloned()
}

pub fn scan_models(root: &Path) -> Vec<crate::types::ModelInfo> {
    use crate::types::ModelInfo;

    let models_root = root.join("models");
    let mut all = Vec::new();
    collect_gguf(&models_root, &mut all);
    all.sort();

    let mut groups: BTreeMap<(String, String), Vec<PathBuf>> = BTreeMap::new();
    let mut mmprojs: Vec<PathBuf> = Vec::new();
    for p in &all {
        let name = p.file_name().unwrap_or_default().to_string_lossy();
        if is_mmproj(&name) {
            mmprojs.push(p.clone());
        } else if !is_draft(&name) {
            let parent = p
                .parent()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default();
            groups
                .entry((parent, split_base_key(&name)))
                .or_default()
                .push(p.clone());
        }
    }

    let mut models: Vec<ModelInfo> = Vec::new();
    for ((parent, base), mut files) in groups {
        files.sort();
        let main = files[0].clone();
        let size: u64 = files
            .iter()
            .filter_map(|f| fs::metadata(f).ok())
            .map(|m| m.len())
            .sum();
        let file_name = main
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let parent_path = PathBuf::from(&parent);

        let same_dir_mmproj: Vec<&PathBuf> = mmprojs
            .iter()
            .filter(|m| m.parent() == Some(parent_path.as_path()))
            .collect();
        let mmproj = pick_mmproj(&base, &same_dir_mmproj);

        let meta = gguf::parse_gguf(&main);
        let lower = format!(
            "{} {} {}",
            file_name,
            meta.name.clone().unwrap_or_default(),
            meta.arch.clone().unwrap_or_default()
        )
        .to_lowercase();
        let id = main
            .strip_prefix(&models_root)
            .unwrap_or(&main)
            .to_string_lossy()
            .replace('\\', "/");
        models.push(ModelInfo {
            name: split_base_key(&file_name),
            path: main.to_string_lossy().into_owned(),
            size,
            arch: meta.arch.clone(),
            quant: quant_label(&file_name),
            context: meta.context,
            has_mmproj: mmproj.is_some(),
            mmproj_path: mmproj.map(|p| p.to_string_lossy().into_owned()),
            needs_fork: meta.tensor_types.contains(&142) || meta.tensor_types.contains(&143),
            is_bonsai: lower.contains("bonsai") || meta.hadamard,
            id,
        });
    }
    models.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    models
}
