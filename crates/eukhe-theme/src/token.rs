//! The color tokens of a theme: every color a surface paints has one.

macro_rules! tokens {
    ($($token:ident => $key:literal),+ $(,)?) => {
        /// One color token of a theme file's `colors` section.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Token { $($token),+ }

        impl Token {
            /// Palette indices follow declaration order.
            pub const ALL: [Token; 59] = [$(Self::$token),+];

            /// The theme key and HTML custom property name.
            #[must_use]
            pub fn name(self) -> &'static str {
                match self { $(Self::$token => $key),+ }
            }

            #[must_use]
            pub fn from_name(name: &str) -> Option<Token> {
                match name {
                    $($key => Some(Self::$token),)+
                    _ => None,
                }
            }
        }
    };
}

tokens! {
    Accent => "accent",
    Border => "border",
    BorderAccent => "borderAccent",
    BorderMuted => "borderMuted",
    Success => "success",
    Error => "error",
    Warning => "warning",
    Muted => "muted",
    Dim => "dim",
    Text => "text",
    ThinkingText => "thinkingText",
    UserMessageText => "userMessageText",
    CustomMessageText => "customMessageText",
    CustomMessageLabel => "customMessageLabel",
    RefinementHeader => "refinementHeader",
    RefinementSummary => "refinementSummary",
    ToolTitle => "toolTitle",
    ToolOutput => "toolOutput",
    MdBody => "mdBody",
    MdHeading => "mdHeading",
    MdLink => "mdLink",
    MdLinkUrl => "mdLinkUrl",
    MdCode => "mdCode",
    MdCodeBlock => "mdCodeBlock",
    MdCodeBlockBorder => "mdCodeBlockBorder",
    MdQuote => "mdQuote",
    MdQuoteBorder => "mdQuoteBorder",
    MdHr => "mdHr",
    MdListBullet => "mdListBullet",
    ToolDiffAdded => "toolDiffAdded",
    ToolDiffRemoved => "toolDiffRemoved",
    ToolDiffText => "toolDiffText",
    ToolDiffContext => "toolDiffContext",
    SyntaxComment => "syntaxComment",
    SyntaxKeyword => "syntaxKeyword",
    SyntaxFunction => "syntaxFunction",
    SyntaxVariable => "syntaxVariable",
    SyntaxString => "syntaxString",
    SyntaxNumber => "syntaxNumber",
    SyntaxType => "syntaxType",
    SyntaxOperator => "syntaxOperator",
    SyntaxPunctuation => "syntaxPunctuation",
    EffortLow => "effortLow",
    EffortHigh => "effortHigh",
    ContextHigh => "contextHigh",
    LiftLight => "liftLight",
    LiftDark => "liftDark",
    BashMode => "bashMode",
    SelectedBg => "selectedBg",
    UserMessageBg => "userMessageBg",
    CustomMessageBg => "customMessageBg",
    ToolPendingBg => "toolPendingBg",
    ToolSuccessBg => "toolSuccessBg",
    ToolErrorBg => "toolErrorBg",
    ToolDiffAddedBg => "toolDiffAddedBg",
    ToolDiffRemovedBg => "toolDiffRemovedBg",
    ToolPanelBg => "toolPanelBg",
    Background => "background",
    Foreground => "foreground",
}

#[cfg(test)]
mod tests {
    use super::Token;

    #[test]
    fn from_name_covers_all_tokens_and_is_case_sensitive() {
        for token in Token::ALL {
            assert_eq!(Token::from_name(token.name()), Some(token));
        }
        assert_eq!(Token::from_name("notAToken"), None);
        assert_eq!(Token::from_name("Accent"), None);
    }
}
