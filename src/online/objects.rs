use super::*;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};

const BODY: u64 = 32 * 1024 * 1024;
const ASSET: u64 = files::assets::SYNC_ASSET_LIMIT;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Object {
    sha256: String,
    bytes: u64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Asset {
    sha256: String,
    bytes: u64,
    path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct State {
    title: String,
    body: Object,
    assets: Vec<Asset>,
    tag_ids: Vec<String>,
    trashed: bool,
}

fn name_hash(path: &str) -> Result<String> {
    if !path.starts_with("assets/") || !files::assets::managed_link(path) {
        return Err("不受支持的附件路径".into());
    }
    Ok(path
        .rsplit('/')
        .next()
        .unwrap_or("")
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase())
}

fn verify(data: &[u8], hash: &str, len: u64) -> Result<()> {
    if data.len() as u64 != len || digest(data) != hash {
        return Err("对象长度或 SHA-256 不符，未覆盖本地原件".into());
    }
    Ok(())
}

fn source(root: &Path, path: &str) -> Transfer<File> {
    let f = files::open_managed(&files::asset_path(root, path)?)?;
    if f.metadata().map_err(|e| e.to_string())?.len() > ASSET {
        return Err(Issue::Refused("附件超过 64 MiB，已保留本地版本".into()));
    }
    Ok(f)
}

impl Sync<'_> {
    fn missing(&self, objects: &[Object], purpose: &str) -> Result<BTreeSet<String>> {
        let mut hashes = BTreeSet::new();
        for chunk in objects.chunks(256) {
            let result = self.client.json(
                "POST",
                &format!("/objects/check?epoch={}&purpose={purpose}", self.epoch),
                Some(&json!({"objects":chunk})),
            )?;
            let batch: Vec<String> = serde_json::from_value(result["missing"].clone())
                .map_err(|_| "对象查缺返回格式错误")?;
            hashes.extend(batch);
        }
        Ok(hashes)
    }

    pub(super) fn upload(&self, note: Saved) -> Transfer<Value> {
        files::validate_body(&note.body).map_err(Issue::Refused)?;
        if note.title.chars().count() > 1024 || note.title.contains('\0') {
            return Err(Issue::Refused(
                "笔记标题超过 1024 字符或含空字符，已保留本地版本".into(),
            ));
        }
        let bytes = note.body.as_bytes();
        if bytes.len() as u64 > BODY {
            return Err(Issue::Refused("正文超过 32 MiB，已保留本地版本".into()));
        }
        let body = Object {
            sha256: digest(bytes),
            bytes: bytes.len() as u64,
        };
        let mut paths = BTreeSet::new();
        files::links(&note.body, &mut paths).map_err(Issue::Refused)?;
        if paths.len() > 512 || note.tag_ids.len() > 256 {
            return Err(Issue::Refused("附件或标签数量超过同步限制".into()));
        }
        let mut manifest = Vec::new();
        let mut objects = Vec::new();
        for path in &paths {
            let hash = name_hash(path)?;
            let len = source(self.root, path)?
                .metadata()
                .map_err(|e| e.to_string())?
                .len();
            manifest.push(json!({"path":path,"sha256":hash,"bytes":len}));
            objects.push(Object {
                sha256: hash,
                bytes: len,
            });
        }
        let mut missing = self.missing(&objects, "asset").map_err(Issue::Stop)?;
        for (path, obj) in paths.iter().zip(objects) {
            if missing.remove(&obj.sha256) {
                let mut data = Vec::with_capacity(obj.bytes as usize);
                source(self.root, path)?
                    .take(ASSET + 1)
                    .read_to_end(&mut data)
                    .map_err(|e| e.to_string())?;
                verify(&data, &obj.sha256, obj.bytes)?;
                self.client
                    .put(
                        &format!("/objects/{}?epoch={}&purpose=asset", obj.sha256, self.epoch),
                        &data,
                    )
                    .map_err(Issue::Stop)?;
            } else if files::transfer(source(self.root, path)?, std::io::sink())
                .map_err(|e| e.to_string())?
                != obj.sha256
            {
                return Err("本机附件摘要与路径不符，已保留本地版本".into());
            }
        }
        if !self
            .missing(std::slice::from_ref(&body), "body")
            .map_err(Issue::Stop)?
            .is_empty()
        {
            self.client
                .put(
                    &format!("/objects/{}?epoch={}&purpose=body", body.sha256, self.epoch),
                    bytes,
                )
                .map_err(Issue::Stop)?;
        }
        Ok(
            json!({"body":body,"assets":manifest,"title":note.title,"trashed":note.trashed,"tagIds":note.tag_ids}),
        )
    }

    fn download(&self, hash: &str, len: u64) -> Transfer<Vec<u8>> {
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("对象摘要不正确".into());
        }
        let data = self
            .client
            .get(&format!("/objects/{hash}?epoch={}", self.epoch))
            .map_err(Issue::Stop)?;
        verify(&data, hash, len)?;
        Ok(data)
    }

    pub(super) fn receive(&self, value: &Value) -> Transfer<Saved> {
        let state: State =
            serde_json::from_value(value.clone()).map_err(|_| "云端笔记格式不兼容")?;
        if state.body.bytes > BODY
            || state.assets.len() > 512
            || state.tag_ids.len() > 256
            || state.title.chars().count() > 1024
            || state.title.contains('\0')
        {
            return Err("云端笔记超出限制".into());
        }
        for id in &state.tag_ids {
            files::validate_id(id)?;
        }
        let data = self.download(&state.body.sha256, state.body.bytes)?;
        let body = String::from_utf8(data).map_err(|_| "云端正文不是 UTF-8")?;
        files::validate_body(&body)
            .map_err(|_| "云端正文含空字符，未覆盖本机。请在网页修正正文后重新同步")?;
        let mut paths = BTreeSet::new();
        files::links(&body, &mut paths)?;
        if !paths.iter().eq(state.assets.iter().map(|a| &a.path)) {
            return Err("云端附件清单与正文不一致，未采用该版本".into());
        }
        for file in state.assets {
            if file.bytes > ASSET || file.sha256 != name_hash(&file.path)? {
                return Err("云端附件路径或大小异常".into());
            }
            let dest = self.root.join(&file.path);
            // Check every parent before descending. Flat legacy links and
            // cross-note owners are retained byte-for-byte, without renaming.
            let mut dir = self.root.to_owned();
            let parent = Path::new(&file.path).parent().ok_or("附件目录无效")?;
            for part in parent {
                dir.push(part);
                if !files::present(&dir)? {
                    fs::create_dir(&dir).map_err(|e| e.to_string())?;
                }
                files::regular(&dir, true)?;
            }
            if files::present(&dest)? {
                let stored = source(self.root, &file.path)?;
                if stored.metadata().map_err(|e| e.to_string())?.len() != file.bytes
                    || files::transfer(stored, std::io::sink()).map_err(|e| e.to_string())?
                        != file.sha256
                {
                    return Err("同名附件内容异常，未覆盖本地附件".into());
                }
                continue;
            }
            let data = self.download(&file.sha256, file.bytes)?;
            let tmp = dir.join(format!(".{}.part", ulid::Ulid::new()));
            let mut out = File::create_new(&tmp).map_err(|e| e.to_string())?;
            let result = out.write_all(&data).and_then(|_| out.sync_all());
            drop(out);
            if let Err(e) = result.and_then(|_| files::move_new(&tmp, &dest)) {
                let _ = fs::remove_file(tmp);
                return Err(format!("无法发布附件，{e}").into());
            }
        }
        Ok(Saved {
            body,
            title: state.title,
            trashed: state.trashed,
            tag_ids: state.tag_ids,
        })
    }
}
