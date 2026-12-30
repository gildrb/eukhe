
type TreeNode = {
  entry: SessionEntry;
  children: TreeNode[];
  label: string | undefined;
};

type Gutter = { position: number; show: boolean };

type FlatNode = {
  node: TreeNode;
  indent: number;
  showConnector: boolean;
  isLast: boolean;
  gutters: Gutter[];
  isVirtualRootChild: boolean;
  multipleRoots: boolean;
};

type TreeWalkFrame = [
  node: TreeNode,
  indent: number,
  justBranched: boolean,
  showConnector: boolean,
  isLast: boolean,
  gutters: Gutter[],
  isVirtualRootChild: boolean,
];

type VisibleWalkFrame = [
  nodeId: string,
  indent: number,
  justBranched: boolean,
  showConnector: boolean,
  isLast: boolean,
  gutters: Gutter[],
  isVirtualRootChild: boolean,
];

type FilterMode = "default" | "no-tools" | "user-only" | "labeled-only" | "all";

type FilterButton = HTMLButtonElement & { readonly dataset: DOMStringMap & { readonly filter: FilterMode } };

type CopyLinkButton = HTMLButtonElement & { readonly dataset: DOMStringMap & { readonly entryId: string } };

type ScrollMode = "target" | "bottom" | "none";

type SkillBlock = { name: string; location: string; content: string; userMessage: string | undefined };

type ContentBlockText = { readonly type: string; readonly text?: string };

type FocusedElement = {
  readonly tagName: string;
  readonly isContentEditable?: boolean;
  closest?(selectors: string): Element | null;
};
