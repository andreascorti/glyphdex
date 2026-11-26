//! glyphdex-core: note model, vault and SQLite index. No UI dependencies.

pub mod archive;
pub mod canvas_payload;
pub mod config;
pub mod edit_view;
pub mod inbox;
pub mod index;
pub mod links;
pub mod note;
pub mod note_ops;
pub mod note_order;
pub mod okf;
pub mod open_url;
pub mod report;
pub mod setup;
pub mod task;
pub mod task_edit;
pub mod vault;

pub use index::{Index, IndexError};
pub use note::{Block, BlockKind, Note};
pub use task::{Priority, Task, TaskState};
pub use vault::Vault;
