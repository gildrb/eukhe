//! The rules that run as their compiled Bend models: one module per area
//! (`pub mod <area>;`, one per line), each encoding its input with the wire
//! format, calling its entry and decoding the reply.

pub mod account;
pub mod agent_tree;
pub mod ai_text;
pub mod arg_repair;
pub mod attack;
pub mod autonomous;
pub mod autoresearch;
pub mod aws_text;
pub mod bound;
pub mod budget;
pub mod cache_marks;
pub mod call_lift;
pub mod codemode_id;
pub mod color;
pub mod compactor;
pub mod config;
pub mod cron;
pub mod cvar;
pub mod cvar_layers;
pub mod doc_plan;
pub mod doc_publish;
pub mod err_text;
pub mod error_body;
pub mod fallback;
pub mod frames;
pub mod fsmode;
pub mod glob;
pub mod headless;
pub mod infer_force;
pub mod infer_guard;
pub mod infer_threshold;
pub mod irreversible;
pub mod job_notice;
pub mod kin;
pub mod limits;
pub mod loop_mode;
pub mod mcp_url;
pub mod model_facts;
pub mod model_name;
pub mod model_roles;
pub mod once;
pub mod optchat;
pub mod overflow;
pub mod package_source;
pub mod path_own;
pub mod privacy;
pub mod quirks;
pub mod rebase;
pub mod redirect_input;
pub mod refine_plan;
pub mod restart_turn;
pub mod retry;
pub mod retry_note;
pub mod rlm_query;
pub mod runners;
pub mod scan;
pub mod semver;
pub mod server_peer;
pub mod shape;
pub mod shell;
pub mod slash;
pub mod slash_args;
pub mod stream_failure;
pub mod strength;
pub mod submission;
pub mod task_life;
pub mod theme;
pub mod thread;
pub mod tokens;
pub mod tool_call;
pub mod tool_result;
pub mod tool_surface;
pub mod tui_color;
pub mod undo;
pub mod verify;
pub mod wait;
pub mod wait_any;
pub mod work_left;
pub mod work_list;
pub mod worker;

impl crate::wire::Reader<'_> {
    /// Constructors without payloads, in wire order. The same table bounds
    /// the tag and names its value, including the last constructor.
    fn choice<T: Copy>(
        &mut self,
        expected: &'static str,
        variants: &[T],
    ) -> Result<T, crate::WireError> {
        let count = u32::try_from(variants.len()).expect("rule constructor counts fit in a U32");
        let tag = self.tag_of(count, expected)?;
        Ok(variants[tag as usize])
    }

    /// Check the reply's cardinality against the request before reading any item.
    fn one_per<T>(
        &mut self,
        count: usize,
        expected: &'static str,
        mut read: impl FnMut(&mut Self) -> Result<T, crate::WireError>,
    ) -> Result<Vec<T>, crate::WireError> {
        if self.count()? != count {
            return Err(crate::WireError::Malformed { at: 0, expected });
        }
        let mut items = Vec::with_capacity(count);
        for _ in 0..count {
            items.push(read(self)?);
        }
        Ok(items)
    }
}
