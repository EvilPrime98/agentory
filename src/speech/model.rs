use std::path::{Path, PathBuf};

use futures_channel::mpsc::UnboundedSender;
use sha2::{Digest, Sha256};

use super::config::{ModelFile, ModelSpec, OLD_MODEL_DIR, OLD_MODEL_FILES, TINYASR, models_root};

pub fn dir() -> Option<PathBuf> {
    Some(models_root()?.join(TINYASR.dir))
}

pub fn is_installed() -> bool {
    let Some(dir) = dir() else { return false };
    complete(&TINYASR, &dir)
}

fn complete(spec: &ModelSpec, dir: &Path) -> bool {
    spec.files.iter().all(|f| installed(f, dir))
}

fn installed(file: &ModelFile, dir: &Path) -> bool {
    std::fs::metadata(dir.join(file.name)).is_ok_and(|m| m.len() == file.unpacked_size)
}

pub fn download_size() -> u64 {
    TINYASR.files.iter().map(|f| f.packed_size).sum()
}

pub type Progress = UnboundedSender<u64>;

pub async fn download(progress: Progress) -> Result<(), String> {
    let root = models_root().ok_or("no data directory")?;
    install(&TINYASR, &root.join(TINYASR.dir), &progress).await?;
    remove_old_model(&root);
    Ok(())
}

async fn install(spec: &ModelSpec, dir: &Path, progress: &Progress) -> Result<(), String> {
    tokio::fs::create_dir_all(dir)
        .await
        .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let client = reqwest::Client::new();
    let mut done = 0u64;
    for file in spec.files {
        if installed(file, dir) {
            done += file.packed_size;
            let _ = progress.unbounded_send(done);
            continue;
        }
        let packed = dir.join(format!("{}.gz.part", file.name));
        let part = dir.join(format!("{}.part", file.name));
        let result = async {
            fetch(
                &client,
                file.url,
                &packed,
                file.packed_sha256,
                &mut done,
                progress,
            )
            .await?;
            unpack(&packed, &part, file.unpacked_size).await?;
            tokio::fs::rename(&part, dir.join(file.name))
                .await
                .map_err(|e| format!("cannot install: {e}"))
        }
        .await;
        let _ = tokio::fs::remove_file(&packed).await;
        if let Err(e) = result {
            let _ = tokio::fs::remove_file(&part).await;
            return Err(format!("{}: {e}", file.name));
        }
    }
    Ok(())
}

async fn fetch(
    client: &reqwest::Client,
    url: &str,
    part: &Path,
    sha256: &str,
    done: &mut u64,
    progress: &Progress,
) -> Result<(), String> {
    use tokio::io::AsyncWriteExt as _;

    let mut resp = client
        .get(url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    let mut out = tokio::fs::File::create(part)
        .await
        .map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        hasher.update(&chunk);
        out.write_all(&chunk).await.map_err(|e| e.to_string())?;
        *done += chunk.len() as u64;
        let _ = progress.unbounded_send(*done);
    }
    out.flush().await.map_err(|e| e.to_string())?;
    let digest = format!("{:x}", hasher.finalize());
    if digest != sha256 {
        return Err(format!("checksum mismatch ({digest})"));
    }
    Ok(())
}

async fn unpack(packed: &Path, target: &Path, expected: u64) -> Result<(), String> {
    let (packed, target) = (packed.to_path_buf(), target.to_path_buf());
    let len = tokio::task::spawn_blocking(move || {
        let input = std::fs::File::open(packed)?;
        let mut output = std::fs::File::create(target)?;
        std::io::copy(&mut flate2::read::GzDecoder::new(input), &mut output)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("cannot unpack: {e}"))?;
    if len != expected {
        return Err(format!("unpacked to {len} bytes instead of {expected}"));
    }
    Ok(())
}

/// Frees the space of the model used by earlier versions. A failure is only logged: another running
/// Agentory may have the files open.
fn remove_old_model(root: &Path) {
    let dir = root.join(OLD_MODEL_DIR);
    if !dir.exists() {
        return;
    }
    for name in OLD_MODEL_FILES {
        if let Err(e) = std::fs::remove_file(dir.join(name))
            && e.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!("cannot remove the old speech model file {name}: {e}");
        }
    }
    let empty = std::fs::read_dir(&dir).is_ok_and(|mut entries| entries.next().is_none());
    if empty && let Err(e) = std::fs::remove_dir(&dir) {
        tracing::warn!("cannot remove {}: {e}", dir.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_checksums_are_sha256_hex() {
        for f in TINYASR.files {
            assert_eq!(f.packed_sha256.len(), 64, "{}", f.name);
            assert!(f.packed_sha256.chars().all(|c| c.is_ascii_hexdigit()));
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("agentory-model-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn incomplete_directory_is_not_installed() {
        let dir = temp_dir("incomplete");
        assert!(!complete(&TINYASR, &dir));
        std::fs::write(dir.join(TINYASR.files[0].name), b"short").unwrap();
        assert!(!complete(&TINYASR, &dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn serve_once(body: Vec<u8>) -> String {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model.gz", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0; 4096]);
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        });
        url
    }

    fn install_gzip(dir: &Path, text: &[u8], edit: impl Fn(&mut ModelFile)) -> Result<(), String> {
        use std::io::Write as _;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(text).unwrap();
        let gz = gz.finish().unwrap();
        let mut file = ModelFile {
            name: "model.bin",
            packed_sha256: format!("{:x}", Sha256::digest(&gz)).leak(),
            packed_size: gz.len() as u64,
            unpacked_size: text.len() as u64,
            url: serve_once(gz).leak(),
        };
        edit(&mut file);
        let spec = ModelSpec {
            dir: "unused",
            files: Box::leak(Box::new([file])),
        };
        let (tx, mut rx) = futures_channel::mpsc::unbounded();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(install(&spec, dir, &tx))?;
        assert!(complete(&spec, dir));
        let mut last = 0;
        while let Ok(bytes) = rx.try_recv() {
            last = bytes;
        }
        assert_eq!(last, spec.files[0].packed_size);
        Ok(())
    }

    fn names(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    #[test]
    fn a_gzip_is_unpacked_and_installed() {
        let dir = temp_dir("install");
        install_gzip(&dir, b"some model weights", |_| {}).unwrap();
        assert_eq!(names(&dir), ["model.bin"]);
        let text = std::fs::read(dir.join("model.bin")).unwrap();
        assert_eq!(text, b"some model weights");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_wrong_hash_or_length_leaves_no_file() {
        let dir = temp_dir("reject");
        let hash = install_gzip(&dir, b"weights", |f| {
            f.packed_sha256 = TINYASR.files[0].packed_sha256
        });
        assert!(hash.unwrap_err().contains("checksum mismatch"));
        assert!(names(&dir).is_empty());
        let length = install_gzip(&dir, b"weights", |f| f.unpacked_size += 1);
        assert!(length.unwrap_err().contains("unpacked to 7 bytes"));
        assert!(names(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_old_model_goes_but_other_files_stay() {
        let root = temp_dir("old");
        let old = root.join(OLD_MODEL_DIR);
        let fill = || {
            std::fs::create_dir_all(&old).unwrap();
            for name in OLD_MODEL_FILES {
                std::fs::write(old.join(name), b"x").unwrap();
            }
        };
        fill();
        remove_old_model(&root);
        assert!(!old.exists());

        fill();
        std::fs::write(old.join("notes.txt"), b"mine").unwrap();
        remove_old_model(&root);
        assert_eq!(names(&old), ["notes.txt"]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
