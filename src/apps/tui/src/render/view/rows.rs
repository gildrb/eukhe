use super::AgentView;
use crate::preferences::theme::ThemeColor;
use crate::status::studio::Layout;
use crate::transcript::chat::{
  render_assistant_blocks, render_text_rows, render_user_block, ChatEntry,
};
use crate::Line;

impl AgentView {
  pub(super) fn conversation_leading(&self, index: usize) -> bool {
    match index.checked_sub(1).map(|above| &self.chat[above]) {
      Some(ChatEntry::Assistant(message)) => !message.renders_rows(),
      Some(preceding) => !Self::is_compact_neighbor(preceding),
      None => true,
    }
  }

  pub(super) fn render_entry(&self, index: usize, width: usize, tail: Option<usize>) -> Vec<Line> {
    let detail = self.detail;
    let first = index == 0;
    let start = |len: usize| tail.map_or(0, |rows| len.saturating_sub(rows));
    let mut rendered = match &self.chat[index] {
      ChatEntry::Status { text, kind } => {
        let (color, foldable) = match kind {
          crate::transcript::chat::StatusKind::Info => (ThemeColor::Dim, true),
          crate::transcript::chat::StatusKind::Warning => (ThemeColor::Warning, false),
          crate::transcript::chat::StatusKind::Error => (ThemeColor::Error, false),
        };
        let style = self.theme.fg_style(color);
        let mut rows = Vec::new();
        rows.push(Vec::new());
        let body = render_text_rows(text, style, width);
        rows.extend(crate::transcript::chat::fold_rows(
          body,
          foldable,
          detail,
          &self.theme,
          width,
          1,
        ));
        rows
      }
      ChatEntry::User { text } => {
        let mut rows = Vec::new();
        if !first && !matches!(self.chat[index - 1], ChatEntry::SkillInvocation(_)) {
          rows.push(Vec::new());
        }
        rows.extend(match self.layout {
          Layout::Terminal => render_user_block(text, &self.theme, &self.code_block_indent, width),
          Layout::Studio => {
            crate::status::studio::user_bubble(text, &self.theme, &self.code_block_indent, width)
          }
        });
        rows
      }
      ChatEntry::SlashCommand { text } => {
        let mut rows = Vec::new();
        if !first {
          rows.push(Vec::new());
        }
        rows.extend(crate::transcript::chat_slash::render_slash_command(
          text,
          &self.theme,
          width,
        ));
        rows
      }
      ChatEntry::CompactionSummary {
        summary,
        tokens_before,
        custom_instructions,
      } => {
        let mut rows = Vec::new();
        if !first {
          rows.push(Vec::new());
        }
        rows.extend(
          crate::transcript::compaction_row::render_compaction_summary(
            summary,
            *tokens_before,
            custom_instructions.as_deref(),
            detail.tool_output_expanded(),
            &self.theme,
            width,
          ),
        );
        rows
      }
      ChatEntry::Assistant(message) => {
        let paced = self.paced_message(index, message);
        if message.streaming || paced.is_some() {
          let shown = paced.as_ref().unwrap_or(message);
          return self.with_streaming_rows(index, shown, width, |rows| {
            rows[start(rows.len())..].to_vec()
          });
        }
        self.md_caches.borrow_mut().remove(&index);
        render_assistant_blocks(
          message,
          detail,
          &self.theme,
          &self.code_block_indent,
          width,
          &mut crate::render::markdown::MarkdownBlockCache::default(),
          crate::transcript::chat::AssistantThinking {
            expanded: &|block| self.expanded_thinking.contains(&(index, block)),
            meta: &|block| self.thinking_meta.get(&(index, block)).copied(),
          },
        )
      }
      ChatEntry::Tool(card) => {
        let mut rows: Vec<Line> = Vec::new();
        if self.conversation_leading(index) {
          rows.push(Vec::new());
        }
        let render = |card_width| {
          crate::transcript::tool_card::render_tool_card(
            card,
            self.pulse_frame,
            detail,
            &self.theme,
            card_width,
            self.show_images,
          )
        };
        rows.extend(match self.layout {
          Layout::Terminal => render(width),
          Layout::Studio => crate::status::studio::work_log(
            render(width.saturating_sub(crate::status::studio::WORK_LOG_INDENT)),
            &self.theme,
          ),
        });
        self.previews.append(
          &mut rows,
          card.attachments(self.show_images),
          width,
          self.terminal_rows,
        );
        rows
      }
      ChatEntry::BashExecution(card) => {
        let mut rows: Vec<Line> = Vec::new();
        if !card.suppress_leading_space {
          rows.push(Vec::new());
        }
        let cancel_hint = self.editor.keybindings().key_text("tui.select.cancel");
        rows.extend(crate::transcript::bash_card::render_bash_execution(
          card,
          self.pulse_frame,
          detail.tool_output_expanded(),
          &cancel_hint,
          &self.theme,
          width,
        ));
        rows
      }
      ChatEntry::AgentMessage(row) => {
        crate::transcript::custom_message::render::render_agent_message(
          row,
          detail,
          &self.theme,
          width,
          self.conversation_leading(index),
        )
      }
      ChatEntry::SkillInvocation(row) => {
        crate::transcript::custom_message::skill_invocation::render_skill_invocation(
          row,
          detail,
          &self.theme,
          width,
          !first,
        )
      }
      ChatEntry::InjectedPrompt(row) => {
        crate::transcript::custom_message::injected_prompt::render_injected_prompt(
          row,
          detail,
          &self.theme,
          width,
          !matches!(
            index.checked_sub(1).map(|above| &self.chat[above]),
            Some(ChatEntry::InjectedPrompt(_))
          ),
        )
      }
      ChatEntry::ShellCompletion(row) => {
        crate::transcript::custom_message::render::render_shell_completion(
          row,
          detail,
          &self.theme,
          width,
          self.conversation_leading(index),
        )
      }
      ChatEntry::RefinementOutcome(row) => {
        crate::transcript::custom_message::refinement::render_refinement_outcome(
          row,
          detail,
          &self.theme,
          width,
        )
      }
      ChatEntry::CustomPanel(row) => {
        crate::transcript::custom_message::render::render_custom_panel(row, &self.theme, width)
      }
      ChatEntry::ChatView(view) => crate::transcript::chat_view_block::render_chat_view(
        view,
        detail,
        &self.theme,
        width,
        !first,
      ),
      ChatEntry::Swarm(row) => {
        crate::agents::swarm_block::render_swarm_row(row, detail, &self.theme, width, !first)
      }
      ChatEntry::TurnFooter(usage) => {
        let mut rows = vec![Vec::new()];
        rows.extend(crate::status::turn_usage::render_turn_footer(
          usage,
          &self.theme,
          width,
        ));
        rows
      }
    };
    rendered.drain(..start(rendered.len()));
    rendered
  }
}
