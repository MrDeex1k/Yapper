//! Saves downloaded files without replacing the ones that exist.

use std::{
    env,
    ffi::OsStr,
    fs::File,
    io,
    path::{Path, PathBuf},
};

use tokio::sync::watch;

use crate::{
    api::{Attachment, Error, Session},
    field::safe_text,
};

/// The longest file name that common file systems accept.
const MAX_NAME_BYTES: usize = 255;

/// How many files with the same name one folder may hold.
const MAX_COPIES: usize = 999;

/// Downloads a file into the folder and returns its path.
/// The file appears only when all of it has arrived, so a dropped future leaves nothing.
pub(crate) async fn save(
    session: &Session,
    attachment: &Attachment,
    folder: PathBuf,
    received: watch::Sender<u64>,
) -> Result<PathBuf, Error> {
    let name = safe_name(&attachment.name);
    let (file, partial) = blocking({
        let folder = folder.clone();
        move || {
            // The default of this crate is a file that only its owner can read.
            tempfile::Builder::new()
                .prefix(".yapper-")
                .suffix(".part")
                .make_in(folder, |path| File::create_new(path))
        }
    })
    .await?
    .into_parts();
    let mut file = tokio::fs::File::from_std(file);
    session.download(attachment, &mut file, &received).await?;
    drop(file);
    blocking(move || persist(partial, &folder, &name)).await
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> Result<T, Error> {
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(_)) | Err(_) => Err(Error::FileNotSaved),
    }
}

/// Gives the file its name, or the next free one.
fn persist(mut partial: tempfile::TempPath, folder: &Path, name: &str) -> io::Result<PathBuf> {
    for copy in 1..=MAX_COPIES {
        let path = folder.join(numbered(name, copy));
        let failure = match partial.persist_noclobber(&path) {
            Ok(()) => return Ok(path),
            Err(failure) => failure,
        };
        partial = failure.path;
        if path.symlink_metadata().is_ok() {
            continue;
        }
        // Some file systems, such as exFAT, cannot refuse to replace a file in one step.
        partial.persist(&path)?;
        return Ok(path);
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Adds a number before the extension of every copy after the first.
fn numbered(name: &str, copy: usize) -> String {
    let (stem, extension) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    };
    let ending = if copy == 1 {
        extension.to_owned()
    } else {
        format!(" ({copy}){extension}")
    };
    if ending.len() >= MAX_NAME_BYTES {
        return shortened(name, MAX_NAME_BYTES).to_owned();
    }
    let stem = shortened(stem, MAX_NAME_BYTES - ending.len());
    format!("{stem}{ending}")
}

fn shortened(text: &str, limit: usize) -> &str {
    &text[..text.floor_char_boundary(limit)]
}

/// Replaces what a file name must not contain on Windows, macOS, or Linux.
fn safe_name(name: &str) -> String {
    let mut name: String = safe_text(name)
        .chars()
        .map(|character| match character {
            '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            character => character,
        })
        .collect();
    // Windows drops trailing dots, and names of only dots mean folders.
    name.truncate(name.trim_end_matches(['.', ' ']).len());
    if name.is_empty() {
        return "file".to_owned();
    }
    // A hidden file could change how programs work, for example in the home folder.
    if name.starts_with('.') {
        name.replace_range(..1, "_");
    }
    if is_device(&name) {
        name.insert(0, '_');
    }
    name
}

/// Returns whether Windows opens a device instead of a file with this name.
fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default();
    let stem = stem.trim_end().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|port| {
            stem.strip_prefix(port).is_some_and(|number| {
                let mut digits = number.chars();
                matches!(digits.next(), Some('1'..='9' | '¹' | '²' | '³'))
                    && digits.next().is_none()
            })
        })
}

/// Returns the folder that the user wrote, with `~` for the home folder.
pub(crate) fn folder(text: &str) -> PathBuf {
    let text = text.trim();
    let home = text
        .strip_prefix('~')
        .filter(|rest| rest.is_empty() || rest.starts_with(['/', std::path::MAIN_SEPARATOR]));
    match (home, env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest.trim_start_matches(['/', '\\'])),
        _ => PathBuf::from(text),
    }
}

/// Returns the folder for downloads, or the home folder when there is none.
pub(crate) fn download_folder() -> PathBuf {
    let home = env::home_dir().unwrap_or_default();
    let config = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(".config"));
    // Linux desktops translate the name of this folder and keep it in this file.
    let translated = std::fs::read_to_string(config.join("user-dirs.dirs"))
        .ok()
        .filter(|_| cfg!(target_os = "linux"))
        .and_then(|dirs| translated_downloads(&dirs, home.as_os_str()));
    [translated, Some(home.join("Downloads"))]
        .into_iter()
        .flatten()
        .find(|path| path.is_dir())
        .unwrap_or(home)
}

fn translated_downloads(dirs: &str, home: &OsStr) -> Option<PathBuf> {
    let value = dirs
        .lines()
        .find_map(|line| line.trim().strip_prefix("XDG_DOWNLOAD_DIR="))?
        .trim_matches('"');
    match value.strip_prefix("$HOME") {
        Some(rest) => Some(Path::new(home).join(rest.trim_start_matches('/'))),
        None => Some(PathBuf::from(value)).filter(|path| path.is_absolute()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tests::{account_session, serve};
    use uuid::Uuid;

    #[test]
    fn file_names_stay_in_the_folder() {
        for (name, expected) in [
            ("raport końcowy.pdf", "raport końcowy.pdf"),
            ("../../etc/passwd", "_._.._etc_passwd"),
            ("a\\b:c.txt", "a_b_c.txt"),
            ("..", "file"),
            ("photo\u{202e}gpj.exe\n", "photogpj.exe"),
            (".bashrc", "_bashrc"),
            ("nul.txt", "_nul.txt"),
            ("COM1", "_COM1"),
            ("common.txt", "common.txt"),
            ("notes. ", "notes"),
        ] {
            assert_eq!(safe_name(name), expected, "name {name:?}");
        }
    }

    #[test]
    fn copies_keep_the_extension_and_fit_the_file_system() {
        assert_eq!(numbered("a.tar.gz", 1), "a.tar.gz");
        assert_eq!(numbered("a.pdf", 2), "a (2).pdf");
        assert_eq!(numbered("notes", 3), "notes (3)");
        let long = numbered(&format!("{}.pdf", "ż".repeat(127)), 2);
        assert!(long.len() <= MAX_NAME_BYTES, "{} bytes", long.len());
        assert!(long.ends_with("ż (2).pdf"));
    }

    #[test]
    fn the_folder_for_downloads_follows_the_desktop() {
        let read = |dirs| translated_downloads(dirs, OsStr::new("/home/ada"));
        assert_eq!(
            read("# x\nXDG_DESKTOP_DIR=\"$HOME/Pulpit\"\nXDG_DOWNLOAD_DIR=\"$HOME/Pobrane\"\n"),
            Some(PathBuf::from("/home/ada/Pobrane"))
        );
        // On Windows a path without a drive is not absolute.
        let absolute = if cfg!(windows) { "C:/data" } else { "/data" };
        let line = format!("XDG_DOWNLOAD_DIR=\"{absolute}\"");
        assert_eq!(read(&line), Some(PathBuf::from(absolute)));
        assert_eq!(read("XDG_DOWNLOAD_DIR=\"files\""), None);
        assert_eq!(folder(" ~/x "), env::home_dir().unwrap().join("x"));
        assert_eq!(folder("~ada"), PathBuf::from("~ada"));
    }

    #[tokio::test]
    async fn only_a_whole_download_appears_and_it_replaces_nothing() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("notes.txt"), "mine").unwrap();
        // The server sends five bytes, so the first download ends too early.
        for (size, reply, expected, files) in [
            (6, "200 OK\nhello", Err(Error::Network), 1),
            (4, "200 OK\nhello", Err(Error::Data), 1),
            (
                5,
                "503 Service Unavailable\n{\"code\":\"storage_unavailable\"}",
                Err(Error::FileStorage),
                1,
            ),
            (
                5,
                "410 Gone\n{\"code\":\"attachment_unavailable\"}",
                Err(Error::Gone),
                1,
            ),
            (5, "200 OK\nhello", Ok("notes (2).txt"), 2),
        ] {
            let (origin, requests) = serve(vec![reply]);
            let attachment = Attachment {
                id: Uuid::nil(),
                name: "notes.txt".into(),
                size,
            };
            let result = save(
                &account_session(&origin).await,
                &attachment,
                folder.path().to_owned(),
                watch::Sender::new(0),
            )
            .await;
            assert_eq!(
                result,
                expected.map(|name| folder.path().join(name)),
                "size {size}, reply {reply:?}"
            );
            assert_eq!(std::fs::read_dir(&folder).unwrap().count(), files);
            assert_eq!(
                requests.join().unwrap(),
                ["/api/v1/attachments/00000000-0000-0000-0000-000000000000/content"]
            );
        }
        let read = |name| std::fs::read_to_string(folder.path().join(name)).unwrap();
        assert_eq!(read("notes.txt"), "mine");
        assert_eq!(read("notes (2).txt"), "hello");
    }
}
