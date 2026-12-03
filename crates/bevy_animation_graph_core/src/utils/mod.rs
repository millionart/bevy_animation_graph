pub mod delaunay;
pub mod geometry;
pub mod loading;
pub mod sorted_map;
pub mod testing;

use std::path::PathBuf;

use bevy::asset::AssetPath;

/// Normalize an [`AssetPath`] to use forward slashes, ensuring portability across platforms.
///
/// On Windows, `std::path::Path` uses backslashes as separators. This function converts them to
/// forward slashes so that serialized asset paths can be loaded on any platform.
pub fn normalize_asset_path(path: AssetPath<'static>) -> AssetPath<'static> {
    let normalized = AssetPath::from_path_buf(PathBuf::from(
        path.path().to_string_lossy().replace('\\', "/"),
    )).with_source(path.source().clone_owned());
    match path.label() {
        Some(label) => normalized.with_label(label.to_string()).into_owned(),
        None => normalized.into_owned(),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_normalization_retains_named_source_and_label() {
        let path = AssetPath::parse("embedded://ALS/rig.glb#Scene0").into_owned();
        assert_eq!(normalize_asset_path(path).to_string(), "embedded://ALS/rig.glb#Scene0");
    }
}
