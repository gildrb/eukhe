import Base

type Verdict is Data:
  ForSession{}
  ForCatalog{}
  NotRun{}

def catalog() -> List<&2, String>:
  ["list_saved_sessions", "rename_saved_session", "cron_list", "heartbeats_list"]

def session() -> List<&2, String>:
  ["rename", "cancel_prompt_admission", "abort", "abort_and_send_queued", "abort_bash", "get_session_header", "get_state", "get_connection_state", "get_messages", "get_rlm_children", "get_session_stats", "get_context_tree", "get_commands", "get_resource_snapshot", "get_mcp_connections", "get_model_catalog", "get_available_models", "get_queue", "mutate_queued_message", "clear_queue", "abort_and_clear_queue", "set_model", "cycle_model", "set_scoped_models", "set_thinking_level", "set_service_tier", "cycle_thinking_level", "set_steering_mode", "set_follow_up_mode", "set_auto_compaction", "set_auto_retry", "cvar", "cvar_save", "compact", "abort_compaction", "abort_branch_summary", "abort_retry", "fork", "navigate_tree", "set_session_name", "get_session_context", "get_session_tree", "get_user_messages_for_forking", "get_last_assistant_text", "get_system_prompt", "get_chat_view", "get_memory", "get_memory_tree", "get_state_tree", "get_tool_definition", "workflow_activity", "get_ran_effects", "get_unknown_effects", "undo_turn", "get_turn_diff"]

def same(a: String, b: String) -> Bool:
  match a b:
    case SNil{} SNil{}:
      True{}
    case SNil{} SCon{y, v}:
      False{}
    case SCon{x, u} SNil{}:
      False{}
    case SCon{x, u} SCon{y, v}:
      Bool.and(Char.is_eq(x, y), same(u, v))

def listed(+n: String, xs: List<&2, String>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      Bool.or(same(x, n), listed(n, t))

def verdict.of(cat: Bool, ses: Bool) -> Verdict:
  match cat:
    case True{}:
      ForCatalog{}
    case False{}:
      match ses:
        case True{}:
          ForSession{}
        case False{}:
          NotRun{}

def verdict(+n: String) -> Verdict:
  verdict.of(listed(n, catalog()), listed(n, session()))
