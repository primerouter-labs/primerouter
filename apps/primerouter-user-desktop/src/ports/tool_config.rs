use crate::domain::tool_config::{Backup, Committed, Document, Result, Snapshot, Source, Tool};

pub(crate) trait SourceResolver: Send + Sync {
    fn resolve(&self, credential: &str) -> Result<Source>;
    fn resolve_codex_model_catalog_json(&self, credential: &str) -> Result<String>;
}

pub(crate) trait ConfigFiles: Send + Sync {
    fn path(&self, tool: Tool, document: Document) -> String;
    fn read(&self, tool: Tool, document: Document) -> Result<Snapshot>;
    fn codex_model_catalog_path(&self) -> String;
    fn read_codex_model_catalog(&self) -> Result<Snapshot>;
    fn commit_codex_model_catalog(
        &self,
        expected_revision: &str,
        replacement: Option<&[u8]>,
        restore: bool,
    ) -> Result<Committed>;
    fn migrate_codex_history(&self, original: Option<&[u8]>) -> Result<()>;
    fn backup(&self, tool: Tool, document: Document) -> Result<Option<Backup>>;
    fn commit(
        &self,
        tool: Tool,
        document: Document,
        expected_revision: &str,
        replacement: Option<&[u8]>,
        restore: bool,
    ) -> Result<Committed>;
}
