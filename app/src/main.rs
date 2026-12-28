// SPDX-License-Identifier: MIT
//! LBF View — instant image viewer for Windows.
#![windows_subsystem = "windows"]

mod book;
mod canvas;
mod decode;
mod folder;
mod gui;
mod spread;

use lbf_core::{AppPaths, CommonSettings, ToolInfo, settings as cfg};

pub const TOOL: ToolInfo = ToolInfo { id: "view", name: "LBF View", version: env!("CARGO_PKG_VERSION") };
const FTL: &[(&str, &str)] = &[("en", include_str!("../i18n/en/lbfview.ftl")), ("fa", include_str!("../i18n/fa/lbfview.ftl"))];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let paths = AppPaths::new(TOOL.id);
    let mut common: CommonSettings = cfg::load(&paths.common_file);
    if let Ok(l) = std::env::var("LBF_LANG") {
        common.language = Some(l);
    }
    match std::env::var("LBF_THEME").as_deref() {
        Ok("dark") => common.theme = lbf_core::ThemePref::Dark,
        Ok("light") => common.theme = lbf_core::ThemePref::Light,
        _ => {}
    }
    lbf_i18n::init(FTL, common.language.as_deref());
    lbf_core::crash::install(TOOL, &paths);
    let _com = lbf_win::com::ComGuard::sta();
    lbf_ui::init(common.theme);
    // Absolute, so that the folder can be listed and a book is recognised next time.
    let file = args.into_iter().find(|a| !a.starts_with("--")).map(|a| std::path::absolute(&a).unwrap_or_else(|_| a.into()));
    gui::run(paths, file);
}
