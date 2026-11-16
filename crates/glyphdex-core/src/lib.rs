//! glyphdex-core: note model, vault and SQLite index. No UI dependencies.

pub mod note;
pub mod task;
pub mod vault;

pub use note::{Block, BlockKind, Note};
pub use task::{Priority, Task, TaskState};
pub use vault::Vault;
