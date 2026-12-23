//! `lumen-export` — headless render/export core shared by the App shell and
//! the `lumen` CLI (M2-4). Depends only on `lumen-ir`, `lumen-media` and
//! `lumen-render`, so CLI processes compose and encode exactly like the App
//! (预览 ≡ 导出, architecture §6.2). No window, no Tauri runtime.

mod export_camera;
pub mod export_project;
pub mod export_service;
