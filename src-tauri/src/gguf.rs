use std::collections::BTreeSet;
use std::fs;
use std::io::{BufReader, Read};

#[derive(Debug, Default)]
pub struct GgufMeta {
    pub arch: Option<String>,
    pub name: Option<String>,
    pub context: Option<u64>,
    pub hadamard: bool,
    pub tensor_types: BTreeSet<u32>,
    pub chat_template: Option<String>,
}

struct HeaderReader {
    inner: BufReader<fs::File>,
}

impl HeaderReader {
    fn bytes(&mut self, n: usize) -> Result<Vec<u8>, String> {
        if n > 16 * 1024 * 1024 {
            return Err("gguf header field too large".into());
        }
        let mut buf = vec![0u8; n];
        self.inner
            .read_exact(&mut buf)
            .map_err(|e| format!("failed to read gguf header: {e}"))?;
        Ok(buf)
    }
    fn u32v(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    fn u64v(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.bytes(8)?.try_into().unwrap()))
    }
    fn string(&mut self) -> Result<String, String> {
        let len = usize::try_from(self.u64v()?).map_err(|_| "gguf string too large".to_string())?;
        let b = self.bytes(len)?;
        Ok(String::from_utf8_lossy(&b).into_owned())
    }
    fn skip(&mut self, n: u64) -> Result<(), String> {
        let n = i64::try_from(n).map_err(|_| "gguf field too large".to_string())?;
        self.inner.seek_relative(n).map_err(|e| e.to_string())
    }
    fn skip_value(&mut self, ty: u32) -> Result<(), String> {
        match ty {
            0 | 1 | 7 => self.skip(1),
            2 | 3 => self.skip(2),
            4..=6 => self.skip(4),
            10..=12 => self.skip(8),
            8 => {
                let len = self.u64v()?;
                self.skip(len)
            }
            9 => {
                let elem = self.u32v()?;
                let len = self.u64v()?;
                if len > 1_000_000 {
                    return Err("gguf array too large".into());
                }
                (0..len).try_for_each(|_| self.skip_value(elem))
            }
            _ => Err(format!("unknown gguf metadata type {ty}")),
        }
    }

    fn read_value(&mut self, key: &str, ty: u32, meta: &mut GgufMeta) -> Result<(), String> {
        let is_context = key.ends_with(".context_length");
        match (key, ty) {
            ("general.architecture", 8) => meta.arch = Some(self.string()?),
            ("general.name", 8) => meta.name = Some(self.string()?),
            ("tokenizer.chat_template", 8) => meta.chat_template = Some(self.string()?),
            (_, 4 | 5) if is_context => meta.context = Some(self.u32v()?.into()),
            (_, 10 | 11) if is_context => meta.context = Some(self.u64v()?),
            _ => return self.skip_value(ty),
        }
        Ok(())
    }
}

pub fn parse_gguf(path: &std::path::Path) -> GgufMeta {
    let mut meta = GgufMeta::default();
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return meta,
    };
    let mut r = HeaderReader {
        inner: BufReader::new(file),
    };
    let _ = (|| -> Result<(), String> {
        if r.u32v()? != 0x4655_4747 {
            return Err("not a gguf file".into());
        }
        let version = r.u32v()?;
        let (tensor_count, meta_count) = if version == 1 {
            (u64::from(r.u32v()?), u64::from(r.u32v()?))
        } else {
            (r.u64v()?, r.u64v()?)
        };
        if meta_count > 100_000 || tensor_count > 1_000_000 {
            return Err("implausible gguf header".into());
        }
        for _ in 0..meta_count {
            let key = r.string()?;
            let ty = r.u32v()?;
            if key.to_lowercase().contains("hadamard") {
                meta.hadamard = true;
            }
            r.read_value(&key, ty, &mut meta)?;
        }
        for _ in 0..tensor_count {
            let _name = r.string()?;
            let ndims = r.u32v()?;
            if ndims > 8 {
                return Err("implausible tensor dims".into());
            }
            for _ in 0..ndims {
                let _ = r.u64v()?;
            }
            let ty = r.u32v()?;
            meta.tensor_types.insert(ty);
            let _ = r.u64v()?; // offset
        }
        Ok(())
    })();
    meta
}
