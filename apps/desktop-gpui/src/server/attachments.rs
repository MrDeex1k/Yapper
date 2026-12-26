//! Files in messages: uploads, downloads, and the space that they may use.

use super::{Failure, Session, accept};
use futures_util::stream;
use reqwest::{
    Body, Method, Response,
    header::{AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE, COOKIE},
};
use serde::Deserialize;
use serde_json::json;
use std::{
    io::Cursor,
    path::{Path, PathBuf},
    pin::pin,
    sync::Arc,
    time::Duration,
};
use tokio::{
    fs::File,
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    sync::watch,
    time::timeout,
};
use uuid::Uuid;

/// The server accepts up to 100 MB in one file.
pub const MAX_FILE_BYTES: u64 = 100 * 1024 * 1024;

/// A message holds up to this many files.
pub const MAX_FILES: usize = 4;

/// The longest time that a transfer may take, as on the server.
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(2 * 60 * 60);

/// A transfer ends after this time without progress, as on the server.
const STALL_TIMEOUT: Duration = Duration::from_secs(30);

const CHUNK_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct Attachment {
    pub id: String,
    pub name: String,
    pub size: u64,
    /// Set for images that the server offers as a preview.
    #[serde(default)]
    pub image: Option<ImageInfo>,
}

/// The dimensions already account for the orientation of the image.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
pub struct ImageInfo {
    #[serde(rename = "type")]
    pub media_type: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentStorage {
    pub limit_bytes: u64,
    pub used_bytes: u64,
}

/// What an upload reads.
#[derive(Clone, Debug)]
pub enum Source {
    Path(PathBuf),
    /// Content without a file, such as an image from the clipboard.
    Memory(Arc<[u8]>),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UploadProgress {
    /// The reserved file. Someone who gives up the upload discards it.
    pub id: Option<String>,
    pub sent: u64,
}

type Reader = Box<dyn AsyncRead + Send + Unpin>;

impl Source {
    /// Opens the content with its present size, which may have changed since the file was added.
    async fn open(&self) -> Result<(Reader, u64), Failure> {
        match self {
            Self::Path(path) => {
                let file = File::open(path).await.map_err(|_| Failure::FileRead)?;
                let metadata = file.metadata().await.map_err(|_| Failure::FileRead)?;
                if !metadata.is_file() {
                    return Err(Failure::FileRead);
                }
                Ok((Box::new(file), metadata.len()))
            }
            Self::Memory(bytes) => {
                let size = u64::try_from(bytes.len()).map_err(|_| Failure::FileRead)?;
                Ok((Box::new(Cursor::new(bytes.clone())), size))
            }
        }
    }
}

/// Streams the content and reports how much of it the connection took.
fn upload_body(content: Reader, size: u64, progress: watch::Sender<UploadProgress>) -> Body {
    // A file that grows during the upload still ends at the announced size.
    let content = content.take(size);
    Body::wrap_stream(stream::try_unfold(
        (content, progress),
        |(mut content, progress)| async move {
            let mut chunk = vec![0; CHUNK_BYTES];
            let read = content.read(&mut chunk).await?;
            if read == 0 {
                return Ok::<_, std::io::Error>(None);
            }
            chunk.truncate(read);
            progress.send_modify(|progress| progress.sent += read as u64);
            Ok(Some((chunk, (content, progress))))
        },
    ))
}

/// An unfinished download. It leaves no file behind unless it is renamed first.
struct PartialFile(PathBuf);

impl PartialFile {
    /// Names a file next to the destination, so the rename stays on one disk.
    fn beside(destination: &Path) -> Self {
        Self(destination.with_file_name(format!(".yapper-{}.part", Uuid::new_v4())))
    }
}

impl Drop for PartialFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn content_path(id: &str) -> Result<String, Failure> {
    let id = Uuid::parse_str(id).map_err(|_| Failure::Data)?;
    Ok(format!("/api/v1/attachments/{id}/content"))
}

impl Session {
    /// Reserves space for a file and uploads its content.
    pub async fn upload_attachment(
        &self,
        name: &str,
        source: &Source,
        progress: watch::Sender<UploadProgress>,
    ) -> Result<Attachment, Failure> {
        let (content, size) = source.open().await?;
        if size > MAX_FILE_BYTES {
            return Err(Failure::AttachmentTooLarge);
        }
        let reserved: Attachment = self
            .request(
                Method::POST,
                "/api/v1/attachments",
                Some(json!({ "name": name, "size": size })),
            )
            .await?;
        let path = content_path(&reserved.id)?;
        progress.send_replace(UploadProgress {
            id: Some(reserved.id),
            sent: 0,
        });

        // The reservation has just refreshed a rejected token, and the content is sent once.
        let credential = match &self.account {
            Some(account) => (
                AUTHORIZATION,
                account.bearer(&self.server, &self.cookie, None).await?.0,
            ),
            None => (COOKIE, self.cookie.clone()),
        };
        let mut sent = progress.subscribe();
        let request = self
            .server
            .prepare(Method::PUT, &path, Some((credential.0, &credential.1)))?
            .timeout(TRANSFER_TIMEOUT)
            .header(CONTENT_TYPE, "application/octet-stream")
            .header(CONTENT_LENGTH, size)
            .body(upload_body(content, size, progress))
            .send();
        let mut request = pin!(request);
        let response = loop {
            tokio::select! {
                response = &mut request => break response.map_err(|_| Failure::Network)?,
                moved = timeout(STALL_TIMEOUT, sent.changed()) => {
                    match moved {
                        Ok(Ok(())) => {}
                        // The connection dropped the body, so only the answer is left.
                        Ok(Err(_)) => {
                            break timeout(STALL_TIMEOUT, &mut request)
                                .await
                                .map_err(|_| Failure::Network)?
                                .map_err(|_| Failure::Network)?;
                        }
                        Err(_) => return Err(Failure::Network),
                    }
                }
            }
        };
        accept(response)
            .await
            .map_err(|rejection| rejection.failure)?
            .json()
            .await
            .map_err(|_| Failure::Data)
    }

    /// Gives up a file that no message contains.
    pub async fn discard_attachment(&self, id: &str) -> Result<(), Failure> {
        let id = Uuid::parse_str(id).map_err(|_| Failure::Data)?;
        self.send(
            Method::POST,
            &format!("/api/v1/attachments/{id}/delete"),
            Some(json!({})),
        )
        .await?;
        Ok(())
    }

    async fn attachment_content(&self, id: &str) -> Result<Response, Failure> {
        let path = content_path(id)?;
        timeout(
            STALL_TIMEOUT,
            self.send_within(TRANSFER_TIMEOUT, Method::GET, &path, None),
        )
        .await
        .map_err(|_| Failure::Network)?
    }

    /// Saves a file. The destination appears only when all of it has arrived.
    pub async fn save_attachment(
        &self,
        attachment: &Attachment,
        destination: &Path,
        received: watch::Sender<u64>,
    ) -> Result<(), Failure> {
        let mut response = self.attachment_content(&attachment.id).await?;
        // Declared before the file, so the file is closed when an unfinished one is removed.
        let partial = PartialFile::beside(destination);
        let mut file = File::create_new(&partial.0)
            .await
            .map_err(|_| Failure::FileSave)?;
        let mut size = 0;
        while let Some(chunk) = next_chunk(&mut response).await? {
            let chunk = chunk.as_ref();
            file.write_all(chunk).await.map_err(|_| Failure::FileSave)?;
            size += chunk.len() as u64;
            received.send_replace(size);
        }
        if size != attachment.size {
            return Err(Failure::Network);
        }
        file.sync_all().await.map_err(|_| Failure::FileSave)?;
        drop(file);
        tokio::fs::rename(&partial.0, destination)
            .await
            .map_err(|_| Failure::FileSave)
    }

    /// Reads a whole image into memory. The server previews only images of a limited size.
    pub async fn attachment_bytes(&self, attachment: &Attachment) -> Result<Vec<u8>, Failure> {
        let mut response = self.attachment_content(&attachment.id).await?;
        let mut bytes = Vec::new();
        while let Some(chunk) = next_chunk(&mut response).await? {
            bytes.extend_from_slice(chunk.as_ref());
            if bytes.len() as u64 > attachment.size {
                return Err(Failure::Data);
            }
        }
        if bytes.len() as u64 != attachment.size {
            return Err(Failure::Network);
        }
        Ok(bytes)
    }

    pub async fn attachment_storage(&self) -> Result<AttachmentStorage, Failure> {
        self.request(Method::GET, "/api/v1/attachment-storage", None)
            .await
    }

    pub async fn set_attachment_storage(&self, limit: u64) -> Result<AttachmentStorage, Failure> {
        self.request(
            Method::POST,
            "/api/v1/attachment-storage",
            Some(json!({ "limitBytes": limit })),
        )
        .await
    }
}

async fn next_chunk(response: &mut Response) -> Result<Option<impl AsRef<[u8]> + use<>>, Failure> {
    timeout(STALL_TIMEOUT, response.chunk())
        .await
        .map_err(|_| Failure::Network)?
        .map_err(|_| Failure::Network)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::{Server, tests::serve};
    use reqwest::header::HeaderValue;

    const ID: &str = "0193e2a0-0000-7000-8000-000000000001";
    const FILE: &str = "201 Created\n{\"id\":\"0193e2a0-0000-7000-8000-000000000001\",\"name\":\"notes.txt\",\"size\":5}";

    fn session(origin: &str) -> Session {
        crate::ensure_tls_provider_for_tests();
        Session {
            server: Server {
                origin: origin.parse().unwrap(),
                client: reqwest::Client::new(),
            },
            cookie: HeaderValue::from_static("yapper=test"),
            account: None,
        }
    }

    fn attachment(size: u64) -> Attachment {
        Attachment {
            id: ID.to_owned(),
            name: "notes.txt".to_owned(),
            size,
            image: None,
        }
    }

    #[tokio::test]
    async fn an_upload_reserves_space_and_sends_the_content() {
        let content = format!("/api/v1/attachments/{ID}/content");
        for (reply, expected) in [
            (FILE, Ok(attachment(5))),
            (
                "400 Bad Request\n{\"code\":\"invalid_image\"}",
                Err(Failure::DamagedImage),
            ),
        ] {
            let (origin, requests) = serve(vec![FILE, reply]);
            let (progress, seen) = watch::channel(UploadProgress::default());
            let source = Source::Memory(Arc::from(*b"hello"));
            let result = session(&origin)
                .upload_attachment("notes.txt", &source, progress)
                .await;
            assert_eq!(result, expected);
            assert_eq!(
                *seen.borrow(),
                UploadProgress {
                    id: Some(ID.to_owned()),
                    sent: 5
                }
            );
            assert_eq!(
                requests.join().unwrap(),
                ["/api/v1/attachments", content.as_str()]
            );
        }
    }

    #[tokio::test]
    async fn a_refused_reservation_sends_no_content() {
        let (origin, requests) = serve(vec!["409 Conflict\n{\"code\":\"storage_full\"}"]);
        let (progress, seen) = watch::channel(UploadProgress::default());
        let source = Source::Memory(Arc::from(*b"hello"));
        let result = session(&origin)
            .upload_attachment("notes.txt", &source, progress)
            .await;
        assert_eq!(result, Err(Failure::StorageFull));
        assert_eq!(seen.borrow().id, None);
        assert_eq!(requests.join().unwrap(), ["/api/v1/attachments"]);
    }

    #[tokio::test]
    async fn only_a_whole_download_appears_in_the_folder() {
        let folder = std::env::temp_dir().join(format!("yapper-test-{}", Uuid::new_v4()));
        std::fs::create_dir(&folder).unwrap();
        let destination = folder.join("notes.txt");
        // The server sends five bytes, so the first download ends too early.
        for (size, expected, files) in [(6, Err(Failure::Network), 0), (5, Ok(()), 1)] {
            let (origin, requests) = serve(vec!["200 OK\nhello"]);
            let (progress, received) = watch::channel(0);
            let result = session(&origin)
                .save_attachment(&attachment(size), &destination, progress)
                .await;
            assert_eq!(result, expected, "size {size}");
            assert_eq!(*received.borrow(), 5);
            assert_eq!(std::fs::read_dir(&folder).unwrap().count(), files);
            requests.join().unwrap();
        }
        assert_eq!(std::fs::read(&destination).unwrap(), b"hello");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
