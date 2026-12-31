use super::{
    Access, Book, CancellationToken, LifeCommand, LifeResult, Result, TurnError, checkCancel, query,
    serviceError, storageError,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use coda_contracts::{LifeAsset, LifeUpload};
use coda_core::storage::{ScopedFiles, WriteMode};
use sha2::{Digest, Sha256};

pub(super) const limit: usize = 16 * 1024 * 1024;
pub(super) const folder: &str = "lifeAssets";

pub(super) struct Attachment {
    pub meta: LifeAsset,
    pub bytes: Vec<u8>,
}

fn invalid() -> TurnError {
    TurnError::bad("请提供不超过 16 MB 的图片、PDF、文本或音频")
}

impl Attachment {
    pub fn decode(upload: &LifeUpload) -> Result<Self> {
        if upload.content.len() > limit.div_ceil(3) * 4 {
            return Err(invalid());
        }
        let bytes = STANDARD.decode(&upload.content).map_err(|_| invalid())?;
        Self::check(&upload.name, bytes)
    }

    pub fn check(name: &str, bytes: Vec<u8>) -> Result<Self> {
        let name = name.trim();
        if name.is_empty()
            || name.len() > 255
            || name.contains(['/', '\\', ':'])
            || name.chars().any(char::is_control)
            || matches!(name, "." | "..")
            || bytes.is_empty()
            || bytes.len() > limit
        {
            return Err(invalid());
        }
        let mime = match name
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "pdf" if bytes.starts_with(b"%PDF-") => "application/pdf",
            "jpg" | "jpeg" if bytes.starts_with(&[0xff, 0xd8, 0xff]) => "image/jpeg",
            "png" if bytes.starts_with(b"\x89PNG\r\n\x1a\n") => "image/png",
            "webp" if bytes.get(8..12) == Some(b"WEBP") => "image/webp",
            "gif" if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") => "image/gif",
            "heic" | "heif"
                if bytes.get(4..8) == Some(b"ftyp")
                    && bytes.get(8..12).is_some_and(|brand| {
                        [b"heic", b"heix", b"hevc", b"hevx", b"mif1", b"msf1"]
                            .iter()
                            .any(|b| brand == *b)
                    }) =>
            {
                "image/heic"
            }
            "txt" | "md" if std::str::from_utf8(&bytes).is_ok() => "text/plain",
            "wav" if bytes.get(8..12) == Some(b"WAVE") => "audio/wav",
            "m4a" if bytes.get(4..8) == Some(b"ftyp") => "audio/mp4",
            _ => return Err(invalid()),
        };
        if mime.starts_with("image/") && mime != "image/heic" {
            let reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
                .with_guessed_format()
                .map_err(|_| invalid())?;
            let (w, h) = reader.into_dimensions().map_err(|_| invalid())?;
            if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 32_000_000 {
                return Err(TurnError::bad("请缩小图片后再收纳"));
            }
        }
        let meta = LifeAsset {
            digest: format!("{:x}", Sha256::digest(&bytes)),
            name: name.to_owned(),
            mime: mime.to_owned(),
            size: bytes.len() as i64,
        };
        Ok(Self { meta, bytes })
    }

    pub fn save(&self, files: &ScopedFiles, cancel: Option<&CancellationToken>) -> Result<()> {
        if validFile(files, &self.meta.digest) {
            return Ok(());
        }
        checkCancel(cancel)?;
        files.mkdir(folder, true).map_err(storageError)?;
        files
            .write(
                &path(&self.meta.digest)?,
                &self.bytes,
                WriteMode::Atomic,
                None,
            )
            .map_err(storageError)
    }
}

pub(super) fn path(digest: &str) -> Result<String> {
    if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(serviceError());
    }
    Ok(format!("{folder}/{digest}"))
}

pub(super) fn validFile(files: &ScopedFiles, digest: &str) -> bool {
    let Ok(path) = path(digest) else {
        return false;
    };
    files
        .sha256(&path)
        .is_ok_and(|bytes| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>() == digest)
}

pub(super) fn read(files: &ScopedFiles, book: &Book, command: &LifeCommand) -> Result<LifeResult> {
    let id = command.text.as_deref().ok_or_else(invalid)?;
    let asset = book
        .entries
        .get(id)
        .and_then(|e| e.asset.as_ref())
        .ok_or_else(invalid)?;
    let bytes = files
        .read(&path(&asset.digest)?, limit)
        .map_err(storageError)?;
    if format!("{:x}", Sha256::digest(&bytes)) != asset.digest {
        return Err(serviceError());
    }
    let mut result = query::result(book, Access::Page, Vec::new());
    result.file = Some(STANDARD.encode(bytes));
    Ok(result)
}

pub(super) fn remove(files: &ScopedFiles, digest: &str) -> bool {
    let Ok(file) = path(digest) else { return false };
    match files.remove(&file, false) {
        Ok(()) => true,
        Err(e) => e.code() == "ENOENT",
    }
}

pub(super) fn clear(files: &ScopedFiles) -> Result<()> {
    match files.remove(folder, true) {
        Ok(()) => Ok(()),
        Err(error) if error.code() == "ENOENT" => Ok(()),
        Err(error) => Err(storageError(error)),
    }
}

#[cfg(all(feature = "science", target_os = "macos"))]
fn receiptLine(
    line: coda_science::systemOcr::SystemOcrObservation,
) -> coda_contracts::LifeReceiptLine {
    // 与 iOS 一致，先把两端坐标各自取整，再相减得到宽高。
    fn units(value: f64) -> i64 {
        (value.clamp(0.0, 1.0) * 10_000.0).round() as i64
    }
    let x = units(line.left);
    let y = units(line.top);
    coda_contracts::LifeReceiptLine {
        x,
        y,
        width: units(line.right) - x,
        height: units(line.bottom) - y,
        candidates: line
            .candidates
            .into_iter()
            .map(|candidate| coda_contracts::LifeReceiptCandidate {
                text: candidate.text,
                confidence: units(f64::from(candidate.confidence)),
            })
            .collect(),
    }
}

#[cfg(all(feature = "science", target_os = "macos"))]
pub(crate) async fn recognize(
    upload: &LifeUpload,
    helper: Option<&std::path::Path>,
    includeObservations: bool,
) -> Result<(String, Option<coda_contracts::LifeReceipt>)> {
    let asset = Attachment::decode(upload)?;
    if asset.meta.mime == "text/plain" {
        let text = String::from_utf8(asset.bytes).map_err(|_| invalid())?;
        return Ok((text, None));
    }
    if !asset.meta.mime.starts_with("image/") {
        return Ok((String::new(), None));
    }
    let temp = tempfile::tempdir().map_err(|_| serviceError())?;
    let files = ScopedFiles::openUnleased(temp.path()).map_err(storageError)?;
    files
        .write("source", &asset.bytes, WriteMode::Exclusive, None)
        .map_err(storageError)?;
    let Ok((image, observations)) = coda_science::systemOcr::runSystemOcrImageWithOptions(
        helper,
        &temp.path().join("source"),
        None,
        includeObservations,
        &Default::default(),
    )
    .await
    else {
        return Ok((String::new(), None));
    };
    let receipt = observations
        .filter(|lines| includeObservations && !lines.is_empty())
        .map(|lines| coda_contracts::LifeReceipt {
            digest: asset.meta.digest,
            lines: lines.into_iter().map(receiptLine).collect(),
        });
    Ok((image.text, receipt))
}
