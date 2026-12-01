//! Put one model file on the native clipboard by referencing a staged file.
use super::Representation;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
const PREFIX: &str = "model-";

pub(super) async fn write(extension: &'static str, bytes: Arc<Vec<u8>>) -> Result<(), String> {
    let (directory, path) = crate::task::spawn_blocking(move || {
        let root = crate::compatibility::cache_directory()?.join("clipboard-models");
        stage(&root, extension, &bytes)
            .map_err(|error| format!("Could not stage the 3D model for copying: {error}"))
    })
    .await
    .map_err(|error| error.to_string())??;
    let representations = representations(&path)?;
    publish_staged(directory, async {
        super::invoke("write", &representations).await.map(|_| ())
    })
    .await
}

async fn publish_staged(
    directory: tempfile::TempDir,
    publish: impl std::future::Future<Output = Result<(), String>>,
) -> Result<(), String> {
    // The file can already be referenced when Wayland loses the receipt.
    // Keep it before publication, even if the caller later receives an error.
    let directory = directory.keep();
    publish.await?;
    // A successful replacement lets us reclaim expired copies without
    // removing the file still referenced by a previous clipboard offer.
    let _ = crate::task::spawn_blocking(move || {
        if let Some(root) = directory.parent()
            && let Ok(entries) = fs::read_dir(root)
        {
            for entry in entries.flatten() {
                if entry.file_name().to_string_lossy().starts_with(PREFIX)
                    && entry.file_type().is_ok_and(|kind| kind.is_dir())
                    && entry
                        .metadata()
                        .and_then(|data| data.modified())
                        .is_ok_and(|modified| modified.elapsed().is_ok_and(|age| age > MAX_AGE))
                {
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
        }
    })
    .await;
    Ok(())
}

fn stage(
    root: &Path,
    extension: &str,
    bytes: &[u8],
) -> std::io::Result<(tempfile::TempDir, PathBuf)> {
    let root = std::path::absolute(root)?;
    fs::create_dir_all(&root)?;
    let directory = tempfile::Builder::new().prefix(PREFIX).tempdir_in(root)?;
    let path = directory.path().join(format!("3D model.{extension}"));
    fs::write(&path, bytes)?;
    Ok((directory, path))
}

fn representations(path: &Path) -> Result<Vec<Representation>, String> {
    #[cfg(windows)]
    {
        let path = path
            .to_str()
            .ok_or("The clipboard file path is not valid Unicode")?;
        Ok(vec![Representation::new(
            "dev.reshiki.file-path",
            path.as_bytes(),
        )])
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let uri =
            url::Url::from_file_path(path).map_err(|_| "Could not form a clipboard file URL")?;
        #[cfg(target_os = "macos")]
        {
            Ok(vec![Representation::new(
                "public.file-url",
                uri.as_str().as_bytes(),
            )])
        }
        #[cfg(target_os = "linux")]
        {
            Ok(vec![
                Representation::new("text/uri-list", format!("{uri}\r\n").as_bytes()),
                Representation::new(
                    "x-special/gnome-copied-files",
                    format!("copy\n{uri}").as_bytes(),
                ),
            ])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_unacknowledged_clipboard_offer_keeps_the_staged_file() {
        let root = tempfile::tempdir().unwrap();
        let (directory, file) = stage(root.path(), "glb", b"glTF").unwrap();
        let result = publish_staged(directory, async {
            assert_eq!(fs::read(&file).unwrap(), b"glTF");
            Err("The clipboard did not acknowledge the write".into())
        })
        .await;
        assert!(result.is_err());
        assert_eq!(fs::read(file).unwrap(), b"glTF");
    }

    #[test]
    fn model_files_have_unique_paths_and_real_clipboard_representations() {
        let root = tempfile::tempdir().unwrap();
        let (_first, glb) = stage(root.path(), "glb", b"glTF").unwrap();
        let (_second, other_glb) = stage(root.path(), "glb", b"different model").unwrap();
        let (_third, stl) = stage(root.path(), "stl", b"binary STL").unwrap();
        assert_eq!(fs::read(&glb).unwrap(), b"glTF");
        assert_eq!(fs::read(other_glb).unwrap(), b"different model");
        assert_eq!(fs::read(&stl).unwrap(), b"binary STL");
        for (path, extension) in [(&glb, "glb"), (&stl, "stl")] {
            let representations = representations(path).unwrap();
            let file = representations.first().unwrap();
            let data = String::from_utf8(file.bytes().unwrap()).unwrap();
            #[cfg(windows)]
            {
                assert_eq!(file.kind, "dev.reshiki.file-path");
                assert_eq!(Path::new(&data), path);
            }
            #[cfg(not(windows))]
            {
                assert!(matches!(
                    file.kind.as_str(),
                    "public.file-url" | "text/uri-list"
                ));
                assert!(
                    data.trim_end()
                        .ends_with(&format!("/3D%20model.{extension}"))
                );
                assert_eq!(
                    url::Url::parse(data.trim_end())
                        .unwrap()
                        .to_file_path()
                        .unwrap(),
                    *path
                );
            }
            assert_eq!(path.extension().unwrap(), extension);
        }
    }
}
