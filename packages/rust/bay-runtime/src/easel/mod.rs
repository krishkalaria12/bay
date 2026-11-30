//! Easels (components/library/EaselPage.tsx and packages/desktop easel*.ts): the canvas's editing, how it draws, its
//! export and share snapshot, and its edits saved to library.json. The page is bay-app's easel module.

pub mod draw;
pub mod editor;
pub mod export;
pub mod geometry;
pub mod library;
pub mod sharing;

#[cfg(test)]
mod editor_tests;
