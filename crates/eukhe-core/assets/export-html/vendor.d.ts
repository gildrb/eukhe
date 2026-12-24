
type MarkedToken = { type: string; raw: string; text?: string; tokens?: MarkedToken[] };

type MarkedDelToken = { type: "del"; raw: string; text: string; tokens: MarkedToken[] };

type MarkedLinkToken = {
  type: "link";
  raw: string;
  href: string;
  title?: string | null;
  text: string;
  tokens: MarkedToken[];
};

type MarkedImageToken = { type: "image"; raw: string; href: string; title: string | null; text: string };

type MarkedCodeToken = {
  type: "code";
  raw: string;
  codeBlockStyle?: "indented";
  lang?: string;
  text: string;
  escaped?: boolean;
};

type MarkedCodespanToken = { type: "codespan"; raw: string; text: string };

type MarkedTokenizer = { lexer: { inlineTokens(src: string): MarkedToken[] } };

type MarkedRenderer = { parser: { parseInline(tokens: MarkedToken[]): string } };

type MarkedExtension = {
  breaks?: boolean;
  gfm?: boolean;
  tokenizer?: {
    html?(this: MarkedTokenizer, src: string): MarkedToken | undefined | false;
    tag?(this: MarkedTokenizer, src: string): MarkedToken | undefined | false;
    del?(this: MarkedTokenizer, src: string): MarkedDelToken | undefined | false;
  };
  renderer?: {
    link?(this: MarkedRenderer, token: MarkedLinkToken): string | false;
    image?(this: MarkedRenderer, token: MarkedImageToken): string | false;
    code?(this: MarkedRenderer, token: MarkedCodeToken): string | false;
    codespan?(this: MarkedRenderer, token: MarkedCodespanToken): string | false;
  };
};

declare const marked: {
  use(...extensions: MarkedExtension[]): unknown;
  parse(src: string): string;
};

type HighlightResult = { value: string; language?: string; relevance: number; illegal: boolean };

declare const hljs: {
  highlight(code: string, options: { language: string; ignoreIllegals?: boolean }): HighlightResult;
  highlightAuto(code: string, languageSubset?: string[]): HighlightResult;
  getLanguage(name: string): object | undefined;
};
