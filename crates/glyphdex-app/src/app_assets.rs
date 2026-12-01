//! The app's asset source: the Lucide icons the canvas toolbar uses (not in
//! gpui-kit's default set) on top of gpui-kit's own assets.

use gpui_kit::{AssetSource, SharedString};

gpui_kit::assets::icon_assets!(
    CanvasIcons,
    [
        MousePointer2,
        Square,
        Circle,
        Diamond,
        MoveUpRight,
        Minus,
        Type,
        Undo2,
        Redo2,
        Trash,
        ZoomOut,
        ZoomIn,
        Maximize,
        Copy,
        ClipboardPaste,
        FilePlus,
        ImagePlus,
        Plus,
        FolderPlus,
        FileOutput,
        Pencil,
        FileText,
        Settings,
        FolderOpen,
        Monitor,
        Sun,
        Moon,
        Folder,
        ListCollapse,
        LocateFixed,
        ChevronDown,
        ListChecks,
        Archive,
        ArrowLeft,
        ArrowRight,
        X,
        ArrowUpDown,
        Bold,
        Italic,
        Strikethrough,
        Code,
        Link,
        List,
        ListOrdered,
        ListTodo,
        ListIndentDecrease,
        ListIndentIncrease,
        TextQuote,
        MessageSquareQuote,
        SquareCode,
        SeparatorHorizontal,
        Table,
        Brackets,
        Workflow,
        Ellipsis
    ]
);

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if let Some(bytes) = CanvasIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(CanvasIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::assets::IconName;
    // gpui_kit's glob re-exports GPUI's own `test` macro; keep Rust's built-in one.
    use std::prelude::v1::test;

    #[test]
    fn every_toolbar_icon_resolves_to_svg_bytes() {
        let icons = [
            IconName::MousePointer2,
            IconName::Square,
            IconName::Circle,
            IconName::Diamond,
            IconName::MoveUpRight,
            IconName::Minus,
            IconName::Type,
            IconName::Undo2,
            IconName::Redo2,
            IconName::Trash,
            IconName::ZoomOut,
            IconName::ZoomIn,
            IconName::Maximize,
            IconName::Copy,
            IconName::ClipboardPaste,
            IconName::FilePlus,
            IconName::ImagePlus,
            IconName::Plus,
            IconName::FolderPlus,
            IconName::FileOutput,
            IconName::Pencil,
            IconName::FileText,
            IconName::Settings,
            IconName::FolderOpen,
            IconName::Monitor,
            IconName::Sun,
            IconName::Moon,
            IconName::Folder,
            IconName::ListCollapse,
            IconName::LocateFixed,
            IconName::ChevronDown,
            IconName::ListChecks,
            IconName::Archive,
            IconName::ArrowLeft,
            IconName::ArrowRight,
            IconName::X,
            IconName::ArrowUpDown,
            IconName::Bold,
            IconName::Italic,
            IconName::Strikethrough,
            IconName::Code,
            IconName::Link,
            IconName::List,
            IconName::ListOrdered,
            IconName::ListTodo,
            IconName::ListIndentDecrease,
            IconName::ListIndentIncrease,
            IconName::TextQuote,
            IconName::MessageSquareQuote,
            IconName::SquareCode,
            IconName::SeparatorHorizontal,
            IconName::Table,
            IconName::Brackets,
            IconName::Workflow,
            IconName::Ellipsis,
        ];
        for icon in icons {
            let path = icon.path();
            let bytes = AppAssets
                .load(&path)
                .expect("load")
                .unwrap_or_else(|| panic!("{path} is not served"));
            assert!(bytes.starts_with(b"<svg"), "{path} is not an svg");
        }
    }
}
