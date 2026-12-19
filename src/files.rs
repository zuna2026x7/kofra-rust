use crate::server::*;
use crate::util::*;
use sha2::{Digest, Sha256};
use std::io::{self, Read, Write};
use std::path::PathBuf;

pub struct StoredFile {
    pub key: String,
    pub size: i64,
    pub sha256: String,
}

pub fn stored_path(app: &App, key: &str) -> PathBuf {
    app.cfg.files_dir.join(&key[..2.min(key.len())]).join(key)
}

pub fn valid_storage_key(key: &str) -> bool {
    key.len() == 64
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Stream `src` to a temp file while hashing, then move it into the
/// content-addressed store. Never holds the whole file in memory.
pub fn store_stream<R: Read>(app: &App, src: &mut R, max_bytes: i64) -> ApiResult<StoredFile> {
    let tmp_dir = app.cfg.files_dir.join("tmp");
    std::fs::create_dir_all(&tmp_dir)?;
    let tmp_path = tmp_dir.join(format!("upload-{}", new_uuid()));
    let mut tmp = std::fs::File::create(&tmp_path)?;
    let mut hash = Sha256::new();
    let mut size: i64 = 0;
    let mut buf = [0u8; 64 * 1024];
    let result = (|| -> io::Result<()> {
        loop {
            let want = ((max_bytes + 1 - size).max(0) as usize).min(buf.len());
            if want == 0 {
                break;
            }
            let n = src.read(&mut buf[..want])?;
            if n == 0 {
                break;
            }
            tmp.write_all(&buf[..n])?;
            hash.update(&buf[..n]);
            size += n as i64;
            if size > max_bytes {
                break;
            }
        }
        Ok(())
    })();
    drop(tmp);
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e.into());
    }
    if size > max_bytes {
        let _ = std::fs::remove_file(&tmp_path);
        return err(
            413,
            format!("File is larger than {} MB", max_bytes / 1024 / 1024),
        );
    }
    let key = hex(&hash.finalize());
    let dest = stored_path(app, &key);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if dest.exists() {
        let _ = std::fs::remove_file(&tmp_path);
    } else if let Err(e) = std::fs::rename(&tmp_path, &dest) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e.into());
    }
    Ok(StoredFile {
        sha256: key.clone(),
        key,
        size,
    })
}

pub fn serve_stored(app: &App, req: &Req, key: &str, content_type: &str) -> ApiResult<Resp> {
    if !valid_storage_key(key) {
        return err(404, "Not found");
    }
    let file =
        std::fs::File::open(stored_path(app, key)).map_err(|_| HttpError::new(404, "Not found"))?;
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let (start, take, status) = parse_range(req.header("range"), len);
    let mut resp = file_range_resp(file, start, take, status);
    resp.headers
        .push(("content-type".into(), content_type.into()));
    resp.headers
        .push(("cache-control".into(), "private, max-age=86400".into()));
    resp.headers.push(("accept-ranges".into(), "bytes".into()));
    if status == 206 {
        resp.headers.push((
            "content-range".into(),
            format!("bytes {}-{}/{}", start, start + take - 1, len),
        ));
    }
    Ok(resp)
}

/// Parse a single-range `Range: bytes=a-b` header. Returns (start, len, status).
/// Unsatisfiable or malformed ranges fall back to the full body (200), except
/// a start beyond EOF which Go's ServeContent answers 416 — mirrored here by
/// returning status 416 with zero length via the caller-visible tuple.
pub fn parse_range(header: &str, total: u64) -> (u64, u64, u16) {
    let Some(spec) = header.strip_prefix("bytes=") else {
        return (0, total, 200);
    };
    let spec = spec.split(',').next().unwrap_or("").trim();
    let Some((a, b)) = spec.split_once('-') else {
        return (0, total, 200);
    };
    if a.is_empty() {
        // Suffix range: last N bytes.
        if let Ok(n) = b.parse::<u64>() {
            if n == 0 {
                return (0, total, 200);
            }
            let take = n.min(total);
            return (total - take, take, 206);
        }
        return (0, total, 200);
    }
    let Ok(start) = a.parse::<u64>() else {
        return (0, total, 200);
    };
    if start >= total {
        return (total, 0, 416);
    }
    let end = if b.is_empty() {
        total - 1
    } else {
        match b.parse::<u64>() {
            Ok(v) => v.min(total - 1),
            Err(_) => return (0, total, 200),
        }
    };
    if end < start {
        return (0, total, 200);
    }
    (start, end - start + 1, 206)
}

pub fn sniff_image(b: &[u8]) -> &'static str {
    if b.len() >= 8 && &b[1..4] == b"PNG" {
        return "image/png";
    }
    if b.len() >= 3 && b[0] == 0xff && b[1] == 0xd8 && b[2] == 0xff {
        return "image/jpeg";
    }
    if b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        return "image/webp";
    }
    let head = String::from_utf8_lossy(&b[..b.len().min(2048)]).to_lowercase();
    if head.contains("<svg") {
        return "image/svg+xml";
    }
    ""
}

/* ---------- streaming multipart/form-data parser ---------- */

pub struct Part {
    pub name: String,
    pub filename: Option<String>,
    pub content_type: String,
}

/// Buffered reader over the request body that can stream one part at a time
/// up to the boundary delimiter, holding back only a delimiter-sized tail.
pub struct Multipart<R: Read> {
    reader: R,
    boundary: Vec<u8>, // "--" + boundary
    buf: Vec<u8>,
    eof: bool,
    started: bool,
    finished: bool,
    part_ended: bool,
}

impl<R: Read> Multipart<R> {
    pub fn new(reader: R, content_type: &str) -> Option<Self> {
        let boundary = content_type
            .split(';')
            .map(|s| s.trim())
            .find_map(|s| s.strip_prefix("boundary="))?
            .trim_matches('"')
            .to_string();
        if boundary.is_empty() || boundary.len() > 200 {
            return None;
        }
        Some(Multipart {
            reader,
            boundary: format!("--{boundary}").into_bytes(),
            buf: Vec::new(),
            eof: false,
            started: false,
            finished: false,
            part_ended: false,
        })
    }

    fn fill(&mut self) -> io::Result<()> {
        if self.eof {
            return Ok(());
        }
        let mut chunk = [0u8; 32 * 1024];
        let n = self.reader.read(&mut chunk)?;
        if n == 0 {
            self.eof = true;
        } else {
            self.buf.extend_from_slice(&chunk[..n]);
        }
        Ok(())
    }

    fn fill_until(&mut self, needle: &[u8]) -> io::Result<Option<usize>> {
        loop {
            if let Some(pos) = find_subslice(&self.buf, needle) {
                return Ok(Some(pos));
            }
            if self.eof {
                return Ok(None);
            }
            self.fill()?;
        }
    }

    /// Advance to the next part; returns its headers, body is then read via
    /// `read_part_to` / `read_part_bytes` / `skip_part`.
    pub fn next_part(&mut self) -> io::Result<Option<Part>> {
        if self.finished {
            return Ok(None);
        }
        if !self.started {
            // Skip preamble up to the first boundary line.
            let boundary = self.boundary.clone();
            let Some(pos) = self.fill_until(&boundary)? else {
                self.finished = true;
                return Ok(None);
            };
            self.buf.drain(..pos + self.boundary.len());
            self.started = true;
        }
        // After a boundary: either "--" (end) or CRLF then part headers.
        while self.buf.len() < 2 && !self.eof {
            self.fill()?;
        }
        if self.buf.starts_with(b"--") {
            self.finished = true;
            return Ok(None);
        }
        if self.buf.starts_with(b"\r\n") {
            self.buf.drain(..2);
        } else if self.buf.starts_with(b"\n") {
            self.buf.drain(..1);
        }
        let Some(hend) = self.fill_until(b"\r\n\r\n")? else {
            self.finished = true;
            return Ok(None);
        };
        let header_bytes: Vec<u8> = self.buf.drain(..hend + 4).collect();
        let header_text = String::from_utf8_lossy(&header_bytes);
        let mut name = String::new();
        let mut filename = None;
        let mut content_type = String::new();
        for line in header_text.lines() {
            let Some((k, v)) = line.split_once(':') else {
                continue;
            };
            match k.trim().to_lowercase().as_str() {
                "content-disposition" => {
                    for piece in v.split(';') {
                        let piece = piece.trim();
                        if let Some(val) = piece.strip_prefix("name=") {
                            name = val.trim_matches('"').to_string();
                        } else if let Some(val) = piece.strip_prefix("filename=") {
                            filename = Some(val.trim_matches('"').to_string());
                        }
                    }
                }
                "content-type" => content_type = v.trim().to_string(),
                _ => {}
            }
        }
        self.part_ended = false;
        Ok(Some(Part {
            name,
            filename,
            content_type,
        }))
    }

    fn delimiter(&self) -> Vec<u8> {
        let mut d = b"\r\n".to_vec();
        d.extend_from_slice(&self.boundary);
        d
    }

    /// Stream the current part body into `sink` (at most `limit` bytes are
    /// written; the rest is consumed and discarded). Returns bytes written.
    /// Leaves the parser positioned right after the boundary delimiter.
    pub fn read_part_to<W: Write>(&mut self, sink: &mut W, limit: u64) -> io::Result<u64> {
        let delim = self.delimiter();
        let mut written: u64 = 0;
        loop {
            if let Some(pos) = find_subslice(&self.buf, &delim) {
                let take = (pos as u64).min(limit.saturating_sub(written)) as usize;
                sink.write_all(&self.buf[..take])?;
                written += take as u64;
                self.buf.drain(..pos + delim.len());
                self.part_ended = true;
                return Ok(written);
            }
            if self.eof {
                let take = (self.buf.len() as u64).min(limit.saturating_sub(written)) as usize;
                sink.write_all(&self.buf[..take])?;
                written += take as u64;
                self.buf.clear();
                self.finished = true;
                self.part_ended = true;
                return Ok(written);
            }
            // Flush everything except a tail that could be a split delimiter.
            let keep = delim.len() + 2;
            if self.buf.len() > keep {
                let flush = self.buf.len() - keep;
                let take = (flush as u64).min(limit.saturating_sub(written)) as usize;
                sink.write_all(&self.buf[..take])?;
                written += take as u64;
                self.buf.drain(..flush);
            }
            self.fill()?;
        }
    }

    pub fn read_part_bytes(&mut self, limit: u64) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        self.read_part_to(&mut out, limit)?;
        Ok(out)
    }

    pub fn skip_part(&mut self) -> io::Result<()> {
        self.read_part_to(&mut io::sink(), 0)?;
        Ok(())
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// A Read adapter over one multipart part, for store_stream.
pub struct PartReader<'a, R: Read> {
    pub mp: &'a mut Multipart<R>,
    pending: Vec<u8>,
    done: bool,
}

impl<'a, R: Read> PartReader<'a, R> {
    pub fn new(mp: &'a mut Multipart<R>) -> Self {
        PartReader {
            mp,
            pending: Vec::new(),
            done: false,
        }
    }
}

impl<R: Read> Read for PartReader<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pending.is_empty() {
            if self.done {
                return Ok(0);
            }
            // Pull a bounded slice of the part; read_part_to consumes the
            // whole part though, so instead drain via a small staging vec
            // only when the caller asks. To keep streaming honest we read
            // the part in 64 KiB slices using the internal buffer directly.
            let slice = self.mp.read_part_slice(64 * 1024)?;
            if slice.is_empty() {
                self.done = true;
                return Ok(0);
            }
            self.pending = slice;
        }
        let n = out.len().min(self.pending.len());
        out[..n].copy_from_slice(&self.pending[..n]);
        self.pending.drain(..n);
        Ok(n)
    }
}

impl<R: Read> Multipart<R> {
    /// Read at most `max` bytes of the current part, returning an empty vec
    /// at part end. Used by PartReader for true streaming uploads.
    pub fn read_part_slice(&mut self, max: usize) -> io::Result<Vec<u8>> {
        if self.part_ended {
            return Ok(Vec::new());
        }
        let delim = self.delimiter();
        loop {
            if let Some(pos) = find_subslice(&self.buf, &delim) {
                let take = pos.min(max);
                let out: Vec<u8> = self.buf.drain(..take).collect();
                if take == pos {
                    // Consume the delimiter itself.
                    self.buf.drain(..delim.len());
                    self.part_ended = true;
                }
                return Ok(out);
            }
            if self.eof {
                let take = self.buf.len().min(max);
                let out: Vec<u8> = self.buf.drain(..take).collect();
                if self.buf.is_empty() {
                    self.finished = true;
                    self.part_ended = true;
                }
                return Ok(out);
            }
            let keep = delim.len() + 2;
            if self.buf.len() > keep {
                let avail = self.buf.len() - keep;
                let take = avail.min(max);
                return Ok(self.buf.drain(..take).collect());
            }
            self.fill()?;
        }
    }
}
