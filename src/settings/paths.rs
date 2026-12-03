use std::{
    ops::RangeInclusive,
    path::{Path, PathBuf},
};

/// The background picture: a full path to a file.
pub fn background_image(image: &str) -> anyhow::Result<PathBuf> {
    let path = Path::new(image);
    anyhow::ensure!(
        path.is_absolute(),
        "background_image is {image:?}, not a full path"
    );
    anyhow::ensure!(
        path.is_file(),
        "background_image is {image:?}, which names no file"
    );
    Ok(path.to_path_buf())
}

/// `folder` to start sessions in: a full path that exists.
pub fn start_folder(folder: &str) -> anyhow::Result<PathBuf> {
    let path = Path::new(folder);
    anyhow::ensure!(
        path.is_absolute(),
        "start_folder is {folder:?}, not a full path"
    );
    anyhow::ensure!(
        path.is_dir(),
        "start_folder is {folder:?}, which names no folder"
    );
    Ok(path.to_path_buf())
}

pub(super) fn within<T: PartialOrd + std::fmt::Display>(
    field: &str,
    value: T,
    range: &RangeInclusive<T>,
) -> anyhow::Result<()> {
    anyhow::ensure!(
        range.contains(&value),
        "{field} is {value}, outside {} to {}",
        range.start(),
        range.end()
    );
    Ok(())
}
