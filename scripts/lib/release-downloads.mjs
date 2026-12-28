/** A release may offer both Bay.dmg and the versioned disk image. */
export const downloads = (release, suffix) => release.assets.reduce((sum, asset) => sum + (asset.name.endsWith(suffix) ? asset.download_count : 0), 0);
