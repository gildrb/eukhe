    (function() {
      'use strict';
      const base64 = document.getElementById('session-data').textContent;
      const binary = atob(base64);
      const bytes = new Uint8Array(binary.length);
      for (let i = 0; i < binary.length; i++) {
        bytes[i] = binary.charCodeAt(i);
      }
      // Check the parsed objects in place: the JSONL download includes producer-specific fields.
      function isObject(value: unknown): value is Record<string, unknown> {
        return value !== null && typeof value === 'object' && !Array.isArray(value);
      }

      function isString(value: unknown): value is string {
        return typeof value === 'string';
      }

      function optionalString(value: unknown): boolean {
        return value === undefined || isString(value);
      }

      function optionalNumber(value: unknown): boolean {
        return value === undefined || typeof value === 'number';
      }

      function optionalBoolean(value: unknown): boolean {
        return value === undefined || typeof value === 'boolean';
      }

      function isGit(value: unknown): boolean {
        return isObject(value) && optionalString(value.repoUrl) && optionalString(value.commit) && optionalString(value.branch);
      }

      function isHeader(value: unknown): value is SessionHeader {
        return isObject(value) && value.type === 'session' && isString(value.id) &&
          isString(value.timestamp) && isString(value.cwd) && optionalNumber(value.version) &&
          optionalString(value.parentSession) && optionalNumber(value.rlmDepth) &&
          (value.git === undefined || isGit(value.git));
      }

      function hasTokenCounts(value: unknown): value is Record<string, unknown> {
        return isObject(value) && typeof value.input === 'number' && typeof value.output === 'number' &&
          typeof value.cacheRead === 'number' && typeof value.cacheWrite === 'number';
      }

      function isUsage(value: unknown): boolean {
        return hasTokenCounts(value) && typeof value.totalTokens === 'number' &&
          optionalNumber(value.cacheWrite1h) && optionalNumber(value.reasoning) &&
          hasTokenCounts(value.cost) && typeof value.cost.total === 'number';
      }

      function isText(value: Record<string, unknown>): boolean {
        return value.type === 'text' && isString(value.text) && optionalString(value.textSignature) &&
          (value.cacheBreakpoint === undefined || value.cacheBreakpoint === 'ephemeral');
      }

      function isUserBlock(value: unknown): boolean {
        return isObject(value) && (isText(value) ||
          (value.type === 'image' && isString(value.data) && isString(value.mimeType)));
      }

      function isUserContent(value: unknown): boolean {
        return isString(value) || (Array.isArray(value) && value.every(isUserBlock));
      }

      function isAssistantBlock(value: unknown): boolean {
        if (!isObject(value)) return false;
        switch (value.type) {
          case 'text': return isText(value);
          case 'thinking':
            return isString(value.thinking) && optionalString(value.thinkingSignature) && optionalBoolean(value.redacted);
          case 'toolCall':
            return isString(value.id) && isString(value.name) && isObject(value.arguments) &&
              optionalString(value.thoughtSignature) && optionalString(value.namespace);
          default: return false;
        }
      }

      function isMessage(value: unknown): boolean {
        if (!isObject(value) || typeof value.timestamp !== 'number') return false;
        switch (value.role) {
          case 'user': return isUserContent(value.content);
          case 'assistant':
            return Array.isArray(value.content) && value.content.every(isAssistantBlock) &&
              isString(value.api) && isString(value.provider) && isString(value.model) && isUsage(value.usage) &&
              isString(value.stopReason) && ['pending', 'stop', 'length', 'toolUse', 'error', 'aborted', 'deferred'].includes(value.stopReason) &&
              optionalString(value.responseModel) && optionalString(value.responseId) &&
              optionalString(value.providerThinkingLevel) && optionalString(value.thinkingLevel) &&
              optionalString(value.errorMessage) && optionalString(value.rawStopReason) && optionalString(value.stopReasonRaw) &&
              optionalBoolean(value.endTurn) && optionalNumber(value.durationMs) &&
              (value.deferred === undefined || isObject(value.deferred)) &&
              (value.timing === undefined || isObject(value.timing)) &&
              (value.diagnostics === undefined || (Array.isArray(value.diagnostics) && value.diagnostics.every(isObject)));
          case 'toolResult':
            return isString(value.toolCallId) && optionalString(value.toolName) && typeof value.isError === 'boolean' &&
              Array.isArray(value.content) && value.content.every(isUserBlock) && optionalNumber(value.durationMs) &&
              (value.usage === undefined || isUsage(value.usage)) &&
              (value.nestedCalls === undefined || isObject(value.nestedCalls)) &&
              (value.details === undefined || value.details === null || (isObject(value.details) && optionalString(value.details.diff)));
          case 'bashExecution':
            return value.content === undefined && isString(value.command) && isString(value.output) &&
              optionalNumber(value.exitCode) && typeof value.cancelled === 'boolean' && optionalString(value.artifact) &&
              optionalBoolean(value.excludeFromContext) && (value.omitted === undefined || isObject(value.omitted));
          case 'custom':
            return isString(value.customType) && isUserContent(value.content) && typeof value.display === 'boolean';
          case 'branchSummary':
            return value.content === undefined && isString(value.summary) && isString(value.fromId);
          case 'compactionSummary':
            return value.content === undefined && isString(value.summary) && typeof value.tokensBefore === 'number' &&
              optionalNumber(value.retainedMessageCount) && optionalString(value.customInstructions);
          default: return false;
        }
      }

      function isEntry(value: unknown): value is SessionEntry {
        if (!isObject(value) || !isString(value.id) || !(value.parentId === null || isString(value.parentId)) ||
            !(value.timestamp === null || isString(value.timestamp))) return false;
        switch (value.type) {
          case 'message': return isMessage(value.message);
          case 'thinking_level_change': return isString(value.thinkingLevel);
          case 'service_tier_change':
            return value.serviceTier === null || (isString(value.serviceTier) &&
              ['auto', 'default', 'flex', 'scale', 'priority'].includes(value.serviceTier));
          case 'model_change': return isString(value.provider) && isString(value.modelId);
          case 'compaction':
            return isString(value.summary) && isString(value.firstKeptEntryId) && typeof value.tokensBefore === 'number' &&
              optionalBoolean(value.fromHook) && optionalString(value.customInstructions) &&
              (value.usage === undefined || isUsage(value.usage));
          case 'branch_summary':
            return isString(value.summary) && isString(value.fromId) && optionalBoolean(value.fromHook) &&
              (value.usage === undefined || isUsage(value.usage));
          case 'custom': return isString(value.customType);
          case 'child_usage_attributed':
            return isString(value.targetId) && isUsage(value.childUsage) && isUsage(value.aggregateUsage) &&
              (value.origin === undefined || value.origin === 'spawn_task' || value.origin === 'agent_message' || value.origin === 'direct_user');
          case 'label': return isString(value.targetId) && optionalString(value.label);
          case 'session_info': return optionalString(value.name);
          case 'session_state':
            return isObject(value.state) && (value.state.status === 'active' || value.state.status === 'archived' || value.state.status === 'crash');
          case 'git_state': return isGit(value.git);
          case 'custom_message':
            return isString(value.customType) && typeof value.display === 'boolean' &&
              (value.content === null || isUserContent(value.content));
          default: return false;
        }
      }

      function isTool(value: unknown): value is ExportTool {
        if (!isObject(value) || !isString(value.name) || !isString(value.description) || !isObject(value.parameters)) return false;
        const { properties, required } = value.parameters;
        if (required !== undefined && !(Array.isArray(required) && required.every(isString))) return false;
        if (properties === undefined) return true;
        if (!isObject(properties)) return false;
        for (const prop of Object.values(properties)) {
          if (!isObject(prop) || !optionalString(prop.description) ||
              !(optionalString(prop.type) || (Array.isArray(prop.type) && prop.type.every(isString)))) return false;
        }
        return true;
      }

      function isSession(value: unknown): value is SessionExportData {
        return isObject(value) && isHeader(value.header) && (value.leafId === null || isString(value.leafId)) &&
          Array.isArray(value.entries) && value.entries.every(isEntry) && optionalString(value.systemPrompt) &&
          (value.tools === undefined || (Array.isArray(value.tools) && value.tools.every(isTool)));
      }

      function decodeSession(value: unknown): SessionExportData {
        if (!isSession(value)) throw new TypeError('Invalid embedded session data');
        return value;
      }

      const data = decodeSession(JSON.parse(new TextDecoder('utf-8').decode(bytes)));
      const { header, entries, leafId: defaultLeafId, systemPrompt, tools } = data;
      const injectedParams = document.querySelector<HTMLMetaElement>('meta[name="pi-url-params"]');
      const searchString = injectedParams ? injectedParams.content : window.location.search.substring(1);
      const urlParams = new URLSearchParams(searchString);
      const urlLeafId = urlParams.get('leafId');
      const urlTargetId = urlParams.get('targetId');
      const leafId = urlLeafId || defaultLeafId;
      const byId = new Map<string | null, SessionEntry>();
      for (const entry of entries) {
        byId.set(entry.id, entry);
      }

      const toolCallMap = new Map<string, { name: string; arguments: JsonObject }>();
      for (const entry of entries) {
        if (entry.type === 'message' && entry.message.role === 'assistant') {
          const content = entry.message.content;
          if (Array.isArray(content)) {
            for (const block of content) {
              if (block.type === 'toolCall') {
                toolCallMap.set(block.id, { name: block.name, arguments: block.arguments });
              }
            }
          }
        }
      }

      const labelMap = new Map<string, string>();
      for (const entry of entries) {
        if (entry.type === 'label' && entry.targetId && entry.label) {
          labelMap.set(entry.targetId, entry.label);
        }
      }

      function isRootEntry(entry: SessionEntry): boolean {
        return !entry.parentId || entry.parentId === entry.id;
      }

      function* ancestors(entry: SessionEntry): Generator<SessionEntry> {
        let current: SessionEntry | undefined = entry;
        while (current) {
          yield current;
          if (isRootEntry(current)) break;
          current = byId.get(current.parentId);
        }
      }

      type MessageEntryInfo =
        | { kind: 'user'; role: 'user'; message: UserMessage }
        | { kind: 'assistant'; role: 'assistant'; message: AssistantMessage }
        | { kind: 'toolResult'; role: 'toolResult'; message: ToolResultMessage }
        | { kind: 'bash'; role: 'bashExecution'; message: BashExecutionMessage }
        | { kind: 'other'; role: AgentMessage['role']; message: AgentMessage };

      function classifyMessage(msg: AgentMessage): MessageEntryInfo {
        switch (msg.role) {
          case 'user':
            return { kind: 'user', role: msg.role, message: msg };
          case 'assistant':
            return { kind: 'assistant', role: msg.role, message: msg };
          case 'toolResult':
            return { kind: 'toolResult', role: msg.role, message: msg };
          case 'bashExecution':
            return { kind: 'bash', role: msg.role, message: msg };
          case 'custom':
          case 'branchSummary':
          case 'compactionSummary':
            return { kind: 'other', role: msg.role, message: msg };
        }
      }

      const messageEntryInfos = new Map<string, MessageEntryInfo>();
      for (const entry of entries) {
        if (entry.type !== 'message') continue;
        messageEntryInfos.set(entry.id, classifyMessage(entry.message));
      }

      function messageInfo(entry: SessionEntry): MessageEntryInfo | null {
        return entry.type === 'message' ? messageEntryInfos.get(entry.id) ?? null : null;
      }

      function messageRole(entry: SessionEntry): AgentMessage['role'] | null {
        const info = messageInfo(entry);
        return info === null ? null : info.role;
      }

      function messageSearchText(entry: SessionEntry): string {
        const info = messageInfo(entry);
        if (info?.kind === 'user') {
          const { content } = info.message;
          return typeof content === 'string' ? content : extractContent(content);
        }
        if (info?.kind === 'assistant') return extractContent(info.message.content);
        return '';
      }

      function buildTree(): TreeNode[] {
        const nodeMap = new Map<string, TreeNode>();
        const roots: TreeNode[] = [];

        for (const entry of entries) {
          nodeMap.set(entry.id, {
            entry,
            children: [],
            label: labelMap.get(entry.id)
          });
        }

        for (const entry of entries) {
          const node = nodeMap.get(entry.id);
          if (node === undefined) continue;
          if (isRootEntry(entry)) {
            roots.push(node);
          } else {
            const parent = entry.parentId === null ? undefined : nodeMap.get(entry.parentId);
            if (parent) {
              parent.children.push(node);
            } else {
              roots.push(node);
            }
          }
        }

        function sortChildren(node: TreeNode): void {
          node.children.sort((a, b) =>
            new Date(a.entry.timestamp).getTime() - new Date(b.entry.timestamp).getTime()
          );
          node.children.forEach(sortChildren);
        }
        roots.forEach(sortChildren);

        return roots;
      }

      function buildActivePathIds(targetId: string | null): Set<string> {
        const ids = new Set<string>();
        const start = byId.get(targetId);
        if (start) {
          for (const entry of ancestors(start)) {
            ids.add(entry.id);
          }
        }
        return ids;
      }

      function getPath(targetId: string | null): SessionEntry[] {
        const start = byId.get(targetId);
        return start ? [...ancestors(start)].reverse() : [];
      }

      let treeNodeMap: Map<string, TreeNode> | null = null;

      function findNewestLeaf(nodeId: string): string {
        if (!treeNodeMap) {
          treeNodeMap = new Map();
          const tree = buildTree();
          function mapNodes(node: TreeNode): void {
            treeNodeMap?.set(node.entry.id, node);
            node.children.forEach(mapNodes);
          }
          tree.forEach(mapNodes);
        }

        const node = treeNodeMap.get(nodeId);
        if (!node) return nodeId;

        let current = node;
        while (current.children.length > 0) {
          current = current.children[current.children.length - 1];
        }
        return current.entry.id;
      }

      function flattenTree(roots: TreeNode[], activePathIds: ReadonlySet<string | undefined>): FlatNode[] {
        const result: FlatNode[] = [];
        const multipleRoots = roots.length > 1;

        const containsActive = new Map<TreeNode, boolean>();
        function markActive(node: TreeNode): boolean {
          let has = activePathIds.has(node.entry.id);
          for (const child of node.children) {
            if (markActive(child)) has = true;
          }
          containsActive.set(node, has);
          return has;
        }
        roots.forEach(markActive);

        const stack: TreeWalkFrame[] = [];

        const orderedRoots = [...roots].sort((a, b) =>
          Number(containsActive.get(b)) - Number(containsActive.get(a))
        );
        for (let i = orderedRoots.length - 1; i >= 0; i--) {
          const isLast = i === orderedRoots.length - 1;
          stack.push([orderedRoots[i], multipleRoots ? 1 : 0, multipleRoots, multipleRoots, isLast, [], multipleRoots]);
        }

        while (stack.length > 0) {
          const frame = stack.pop();
          if (frame === undefined) break;
          const [node, indent, justBranched, showConnector, isLast, gutters, isVirtualRootChild] = frame;

          result.push({ node, indent, showConnector, isLast, gutters, isVirtualRootChild, multipleRoots });

          const children = node.children;
          const multipleChildren = children.length > 1;

          const orderedChildren = [...children].sort((a, b) =>
            Number(containsActive.get(b)) - Number(containsActive.get(a))
          );

          let childIndent;
          if (multipleChildren) {
            childIndent = indent + 1;
          } else if (justBranched && indent > 0) {
            childIndent = indent + 1;
          } else {
            childIndent = indent;
          }

          const connectorDisplayed = showConnector && !isVirtualRootChild;
          const currentDisplayIndent = multipleRoots ? Math.max(0, indent - 1) : indent;
          const connectorPosition = Math.max(0, currentDisplayIndent - 1);
          const childGutters = connectorDisplayed
            ? [...gutters, { position: connectorPosition, show: !isLast }]
            : gutters;

          for (let i = orderedChildren.length - 1; i >= 0; i--) {
            const childIsLast = i === orderedChildren.length - 1;
            stack.push([orderedChildren[i], childIndent, multipleChildren, multipleChildren, childIsLast, childGutters, false]);
          }
        }

        return result;
      }

      function buildTreePrefix(flatNode: FlatNode): string {
        const { indent, showConnector, isLast, gutters, isVirtualRootChild, multipleRoots } = flatNode;
        const displayIndent = multipleRoots ? Math.max(0, indent - 1) : indent;
        const connector = showConnector && !isVirtualRootChild ? (isLast ? '└─ ' : '├─ ') : '';
        const connectorPosition = connector ? displayIndent - 1 : -1;

        const totalChars = displayIndent * 3;
        const prefixChars: string[] = [];
        for (let i = 0; i < totalChars; i++) {
          const level = Math.floor(i / 3);
          const posInLevel = i % 3;

          const gutter = gutters.find(g => g.position === level);
          if (gutter) {
            prefixChars.push(posInLevel === 0 ? (gutter.show ? '│' : ' ') : ' ');
          } else if (connector && level === connectorPosition) {
            if (posInLevel === 0) {
              prefixChars.push(isLast ? '└' : '├');
            } else if (posInLevel === 1) {
              prefixChars.push('─');
            } else {
              prefixChars.push(' ');
            }
          } else {
            prefixChars.push(' ');
          }
        }
        return prefixChars.join('');
      }
      let filterMode: FilterMode = 'default';
      let searchQuery = '';


      function extractContent(content: string | readonly ContentBlockText[] | null): string {
        if (typeof content === 'string') return content;
        if (Array.isArray(content)) {
          return content
            .filter(c => c.type === 'text' && c.text)
            .map(c => c.text)
            .join('');
        }
        return '';
      }

      function parseSkillBlock(text: string): SkillBlock | null {
        const match = text.match(/^<skill name="([^"]+)" location="([^"]+)">\n([\s\S]*?)\n<\/skill>(?:\n\n([\s\S]+))?$/);
        if (!match) return null;
        return {
          name: match[1],
          location: match[2],
          content: match[3],
          userMessage: match[4]?.trim() || undefined,
        };
      }

      function getSearchableText(entry: SessionEntry, label: string | undefined): string {
        const parts: string[] = [];
        if (label) parts.push(label);

        switch (entry.type) {
          case 'message': {
            const info = messageInfo(entry);
            if (info === null) break;
            switch (info.kind) {
              case 'user':
              case 'assistant':
                parts.push(info.kind);
                if (messageSearchText(entry)) parts.push(messageSearchText(entry));
                break;
              case 'toolResult':
                parts.push('toolResult');
                break;
              case 'bash':
                parts.push('bashExecution');
                if (info.message.command) parts.push(info.message.command);
                break;
              case 'other':
                parts.push(info.role);
                break;
            }
            break;
          }
          case 'custom_message':
            parts.push(entry.customType);
            parts.push(typeof entry.content === 'string' ? entry.content : extractContent(entry.content));
            break;
          case 'compaction':
            parts.push('compaction');
            break;
          case 'branch_summary':
            parts.push('branch summary', entry.summary);
            break;
          case 'model_change':
            parts.push('model', entry.modelId);
            break;
          case 'thinking_level_change':
            parts.push('thinking', entry.thinkingLevel);
            break;
          case 'service_tier_change':
            parts.push('service tier', entry.serviceTier || 'default');
            if (entry.serviceTier === 'priority') parts.push('fast on');
            break;
          case 'custom':
          case 'child_usage_attributed':
          case 'label':
          case 'session_info':
          case 'session_state':
          case 'git_state':
            break;
        }

        return parts.join(' ').toLowerCase();
      }

      function filterNodes(flatNodes: FlatNode[], currentLeafId: string | null): FlatNode[] {
        const searchTokens = searchQuery.toLowerCase().split(/\s+/).filter(Boolean);

        const filtered = flatNodes.filter(flatNode => {
          const entry = flatNode.node.entry;
          const label = flatNode.node.label;
          const isCurrentLeaf = entry.id === currentLeafId;

          if (isCurrentLeaf) return true;

          const msg = entry.type === 'message' ? entry.message : null;
          if (msg?.role === 'assistant') {
            const blocks = Array.isArray(msg.content) ? msg.content : [];
            const hasText = blocks.some(block => block.type === 'text' && block.text && block.text.trim().length > 0);
            const isErrorOrAborted = msg.stopReason && msg.stopReason !== 'stop' && msg.stopReason !== 'toolUse';
            if (!hasText && !isErrorOrAborted) return false;
          }

          const isSettingsEntry = [
            'label',
            'custom',
            'model_change',
            'thinking_level_change',
            'service_tier_change'
          ].includes(entry.type);
          let passesFilter = true;

          switch (filterMode) {
            case 'user-only':
              passesFilter = messageRole(entry) === 'user';
              break;
            case 'no-tools':
              passesFilter = !isSettingsEntry && messageRole(entry) !== 'toolResult';
              break;
            case 'labeled-only':
              passesFilter = label !== undefined;
              break;
            case 'all':
              passesFilter = true;
              break;
            case 'default':
            default:
              passesFilter = !isSettingsEntry;
              break;
          }

          if (!passesFilter) return false;

          if (searchTokens.length > 0) {
            const nodeText = getSearchableText(entry, label);
            if (!searchTokens.every(t => nodeText.includes(t))) return false;
          }

          return true;
        });

        recalculateVisualStructure(filtered, flatNodes);

        return filtered;
      }

      function recalculateVisualStructure(filteredNodes: FlatNode[], allFlatNodes: FlatNode[]): void {
        if (filteredNodes.length === 0) return;

        const visibleIds = new Set(filteredNodes.map(n => n.node.entry.id));

        const entryMap = new Map<string, FlatNode>();
        for (const flatNode of allFlatNodes) {
          entryMap.set(flatNode.node.entry.id, flatNode);
        }

        function findVisibleAncestor(nodeId: string): string | null {
          let currentId = entryMap.get(nodeId)?.node.entry.parentId;
          while (currentId != null) {
            if (visibleIds.has(currentId)) {
              return currentId;
            }
            currentId = entryMap.get(currentId)?.node.entry.parentId;
          }
          return null;
        }

        const visibleParent = new Map<string, string | null>();
        const visibleChildren: KeyedMap<string | null, string[]> = new Map<string | null, string[], 'keyed'>();
        visibleChildren.set(null, []);

        for (const flatNode of filteredNodes) {
          const nodeId = flatNode.node.entry.id;
          const ancestorId = findVisibleAncestor(nodeId);
          visibleParent.set(nodeId, ancestorId);

          if (!visibleChildren.has(ancestorId)) {
            visibleChildren.set(ancestorId, []);
          }
          visibleChildren.get(ancestorId).push(nodeId);
        }

        const visibleRootIds = visibleChildren.get(null);
        const multipleRoots = visibleRootIds.length > 1;

        const filteredNodeMap = new Map<string, FlatNode>();
        for (const flatNode of filteredNodes) {
          filteredNodeMap.set(flatNode.node.entry.id, flatNode);
        }

        const stack: VisibleWalkFrame[] = [];

        for (let i = visibleRootIds.length - 1; i >= 0; i--) {
          const isLast = i === visibleRootIds.length - 1;
          stack.push([
            visibleRootIds[i],
            multipleRoots ? 1 : 0,
            multipleRoots,
            multipleRoots,
            isLast,
            [],
            multipleRoots
          ]);
        }

        while (stack.length > 0) {
          const frame = stack.pop();
          if (frame === undefined) break;
          const [nodeId, indent, justBranched, showConnector, isLast, gutters, isVirtualRootChild] = frame;

          const flatNode = filteredNodeMap.get(nodeId);
          if (!flatNode) continue;

          flatNode.indent = indent;
          flatNode.showConnector = showConnector;
          flatNode.isLast = isLast;
          flatNode.gutters = gutters;
          flatNode.isVirtualRootChild = isVirtualRootChild;
          flatNode.multipleRoots = multipleRoots;

          const children = visibleChildren.get(nodeId) || [];
          const multipleChildren = children.length > 1;

          let childIndent;
          if (multipleChildren) {
            childIndent = indent + 1;
          } else if (justBranched && indent > 0) {
            childIndent = indent + 1;
          } else {
            childIndent = indent;
          }

          const connectorDisplayed = showConnector && !isVirtualRootChild;
          const currentDisplayIndent = multipleRoots ? Math.max(0, indent - 1) : indent;
          const connectorPosition = Math.max(0, currentDisplayIndent - 1);
          const childGutters = connectorDisplayed
            ? [...gutters, { position: connectorPosition, show: !isLast }]
            : gutters;

          for (let i = children.length - 1; i >= 0; i--) {
            const childIsLast = i === children.length - 1;
            stack.push([
              children[i],
              childIndent,
              multipleChildren,
              multipleChildren,
              childIsLast,
              childGutters,
              false
            ]);
          }
        }
      }
      function shortenPath(p: string): string {
        if (typeof p !== 'string') return '';
        if (p.startsWith('/Users/')) {
          const parts = p.split('/');
          if (parts.length > 2) return '~' + p.slice(('/Users/' + parts[2]).length);
        }
        if (p.startsWith('/home/')) {
          const parts = p.split('/');
          if (parts.length > 2) return '~' + p.slice(('/home/' + parts[2]).length);
        }
        return p;
      }

      function formatToolCall(name: string, args: JsonObject): string {
        switch (name) {
          case 'read': {
            const path = shortenPath(argText(args.path || args.file_path));
            const offset = num(args.offset);
            const limit = num(args.limit);
            let display = path;
            if (offset === null || limit === null) {
              display += ' [invalid arg]';
            } else if (offset !== undefined || limit !== undefined) {
              const start = offset ?? 1;
              const end = limit !== undefined ? start + limit - 1 : '';
              display += `:${start}${end ? `-${end}` : ''}`;
            }
            return `[read: ${display}]`;
          }
          case 'write':
            return `[write: ${shortenPath(argText(args.path || args.file_path))}]`;
          case 'edit':
            return `[edit: ${shortenPath(argText(args.path || args.file_path))}]`;
          case 'bash': {
            const rawCmd = argText(args.command);
            const cmd = rawCmd.replace(/[\n\t]/g, ' ').trim().slice(0, 50);
            return `[bash: ${cmd}${rawCmd.length > 50 ? '...' : ''}]`;
          }
          case 'grep':
            return `[grep: /${argText(args.pattern)}/ in ${shortenPath(argText(args.path) || '.')}]`;
          case 'find':
            return `[find: ${argText(args.pattern)} in ${shortenPath(argText(args.path) || '.')}]`;
          case 'ls':
            return `[ls: ${shortenPath(argText(args.path) || '.')}]`;
          default: {
            const argsStr = JSON.stringify(args).slice(0, 40);
            return `[${name}: ${argsStr}${JSON.stringify(args).length > 40 ? '...' : ''}]`;
          }
        }
      }

      function escapeHtml(text: string): string {
        const div = document.createElement('div');
        div.textContent = text;
        return div.innerHTML;
      }

      function truncate(s: string, maxLen = 100): string {
        if (s.length <= maxLen) return s;
        return s.slice(0, maxLen) + '...';
      }

      function getTreeNodeDisplayHtml(entry: SessionEntry, label: string | undefined): string {
        const normalize: (s: string) => string = s => s.replace(/[\n\t]/g, ' ').trim();
        const labelHtml = label ? `<span class="tree-label">[${escapeHtml(label)}]</span> ` : '';

        switch (entry.type) {
          case 'message': {
            const info = messageInfo(entry);
            switch (info?.kind) {
              case 'user': {
                const skillBlock = parseSkillBlock(messageSearchText(entry));
                if (skillBlock) {
                  let treeHtml = labelHtml + `<span class="tree-role-skill">skill:</span> ${escapeHtml(skillBlock.name)}`;
                  if (skillBlock.userMessage) {
                    treeHtml += ` · <span class="tree-role-user">user:</span> ${escapeHtml(truncate(normalize(skillBlock.userMessage)))}`;
                  }
                  return treeHtml;
                }
                const content = truncate(normalize(extractContent(info.message.content)));
                return labelHtml + `<span class="tree-role-user">user:</span> ${escapeHtml(content)}`;
              }
              case 'assistant': {
                const assistantMsg = info.message;
                const textContent = truncate(normalize(extractContent(assistantMsg.content)));
                if (textContent) {
                  return labelHtml + `<span class="tree-role-assistant">assistant:</span> ${escapeHtml(textContent)}`;
                }
                if (assistantMsg.stopReason === 'aborted') {
                  return labelHtml + `<span class="tree-role-assistant">assistant:</span> <span class="tree-muted">(aborted)</span>`;
                }
                if (assistantMsg.errorMessage) {
                  return labelHtml + `<span class="tree-role-assistant">assistant:</span> <span class="tree-error">${escapeHtml(truncate(assistantMsg.errorMessage))}</span>`;
                }
                return labelHtml + `<span class="tree-role-assistant">assistant:</span> <span class="tree-muted">(no text)</span>`;
              }
              case 'toolResult': {
                const toolResultMsg = info.message;
                const toolCall = toolResultMsg.toolCallId ? toolCallMap.get(toolResultMsg.toolCallId) : null;
                if (toolCall) {
                  return labelHtml + `<span class="tree-role-tool">${escapeHtml(formatToolCall(toolCall.name, toolCall.arguments))}</span>`;
                }
                return labelHtml + `<span class="tree-role-tool">[${escapeHtml(toolResultMsg.toolName || 'tool')}]</span>`;
              }
              case 'bash': {
                const cmd = truncate(normalize(info.message.command || ''));
                return labelHtml + `<span class="tree-role-tool">[bash]:</span> ${escapeHtml(cmd)}`;
              }
              case 'other':
                return labelHtml + `<span class="tree-muted">[${escapeHtml(info.role)}]</span>`;
              case undefined:
                return labelHtml + '';
            }
          }
          case 'compaction':
            return labelHtml + `<span class="tree-compaction">[compaction: ${Math.round(entry.tokensBefore/1000)}k tokens]</span>`;
          case 'branch_summary': {
            const summary = truncate(normalize(entry.summary || ''));
            return labelHtml + `<span class="tree-branch-summary">[branch summary]:</span> ${escapeHtml(summary)}`;
          }
          case 'custom_message': {
            const content = typeof entry.content === 'string' ? entry.content : extractContent(entry.content);
            return labelHtml + `<span class="tree-custom">[${escapeHtml(entry.customType)}]:</span> ${escapeHtml(truncate(normalize(content)))}`;
          }
          case 'model_change':
            return labelHtml + `<span class="tree-muted">[model: ${escapeHtml(entry.modelId)}]</span>`;
          case 'thinking_level_change':
            return labelHtml + `<span class="tree-muted">[thinking: ${escapeHtml(entry.thinkingLevel)}]</span>`;
          case 'service_tier_change':
            return labelHtml + `<span class="tree-muted">[service tier: ${escapeHtml(entry.serviceTier || 'default')}]</span>`;
          case 'custom':
          case 'child_usage_attributed':
          case 'label':
          case 'session_info':
          case 'session_state':
          case 'git_state':
          default:
            return labelHtml + `<span class="tree-muted">[${escapeHtml(entry.type)}]</span>`;
        }
      }
      let currentLeafId: string | null = leafId;
      let currentTargetId: string | null = urlTargetId || leafId;
      let treeRendered = false;

      function renderTree(): void {
        const tree = buildTree();
        const activePathIds: ReadonlySet<string | undefined> = buildActivePathIds(currentLeafId);
        const flatNodes = flattenTree(tree, activePathIds);
        const filtered = filterNodes(flatNodes, currentLeafId);
        const container = document.getElementById('tree-container');

        if (!treeRendered) {
          container.innerHTML = '';

          for (const flatNode of filtered) {
            const entry = flatNode.node.entry;
            const isOnPath = activePathIds.has(entry.id);
            const isTarget = entry.id === currentTargetId;

            const div = document.createElement('div');
            div.className = 'tree-node';
            if (isOnPath) div.classList.add('in-path');
            if (isTarget) div.classList.add('active');
            div.dataset.id = entry.id;

            const prefix = buildTreePrefix(flatNode);
            const prefixSpan = document.createElement('span');
            prefixSpan.className = 'tree-prefix';
            prefixSpan.textContent = prefix;

            const marker = document.createElement('span');
            marker.className = 'tree-marker';
            marker.textContent = isOnPath ? '•' : ' ';

            const content = document.createElement('span');
            content.className = 'tree-content';
            content.innerHTML = getTreeNodeDisplayHtml(entry, flatNode.node.label);

            div.appendChild(prefixSpan);
            div.appendChild(marker);
            div.appendChild(content);
            div.addEventListener('click', () => {
              if (window.getSelection().toString()) return;
              const leafId = findNewestLeaf(entry.id);
              navigateTo(leafId, 'target', entry.id);
            });

            container.appendChild(div);
          }

          treeRendered = true;
        } else {
          const nodes = container.querySelectorAll<HTMLElement>('.tree-node');
          for (const node of nodes) {
            const id = node.dataset.id;
            const isOnPath = activePathIds.has(id);
            const isTarget = id === currentTargetId;

            node.classList.toggle('in-path', isOnPath);
            node.classList.toggle('active', isTarget);

            const marker = node.querySelector('.tree-marker');
            if (marker) {
              marker.textContent = isOnPath ? '•' : ' ';
            }
          }
        }

        document.getElementById('tree-status').textContent = `${filtered.length} / ${flatNodes.length} entries`;

        setTimeout(() => {
          const activeNode = container.querySelector('.tree-node.active');
          if (activeNode) {
            activeNode.scrollIntoView({ block: 'nearest' });
          }
        }, 0);
      }

      function forceTreeRerender(): void {
        treeRendered = false;
        renderTree();
      }
      function formatTokens(count: number): string {
        if (count < 1000) return count.toString();
        if (count < 10000) return (count / 1000).toFixed(1) + 'k';
        if (count < 1000000) return Math.round(count / 1000) + 'k';
        return (count / 1000000).toFixed(1) + 'M';
      }

      function formatTimestamp(ts: string | null): string {
        if (!ts) return '';
        const date = new Date(ts);
        return date.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit', second: '2-digit' });
      }

      function replaceTabs(text: string): string {
        return text.replace(/\t/g, '   ');
      }

      function str(value: JsonValue | undefined): string | null {
        if (typeof value === 'string') return value;
        if (value == null) return '';
        return null;
      }

      function argText(value: JsonValue | undefined): string {
        return str(value) ?? '[invalid arg]';
      }

      function num(value: JsonValue | undefined): number | null | undefined {
        if (typeof value === 'number') return value;
        if (value == null) return undefined;
        return null;
      }

      function getLanguageFromPath(filePath: string): string | undefined {
        const ext = filePath.split('.').pop()?.toLowerCase();
        const extToLang: { [ext: string]: string } = {
          ts: 'typescript', tsx: 'typescript', js: 'javascript', jsx: 'javascript',
          py: 'python', rb: 'ruby', rs: 'rust', go: 'go', java: 'java',
          c: 'c', cpp: 'cpp', h: 'c', hpp: 'cpp', cs: 'csharp',
          php: 'php', sh: 'bash', bash: 'bash', zsh: 'bash',
          sql: 'sql', html: 'html', css: 'css', scss: 'scss',
          json: 'json', yaml: 'yaml', yml: 'yaml', xml: 'xml',
          md: 'markdown', dockerfile: 'dockerfile'
        };
        return extToLang[ext];
      }

      const toolResultByCallId = new Map<string, ToolResultMessage>();
      for (const entry of entries) {
        if (entry.type === 'message' && entry.message.role === 'toolResult') {
          const result = entry.message;
          if (!toolResultByCallId.has(result.toolCallId)) {
            toolResultByCallId.set(result.toolCallId, result);
          }
        }
      }

      function findToolResult(toolCallId: string): ToolResultMessage | null {
        return toolResultByCallId.get(toolCallId) ?? null;
      }

      function formatExpandableOutput(text: string, maxLines: number, lang?: string | null): string {
        text = replaceTabs(text);
        const lines = text.split('\n');
        const displayLines = lines.slice(0, maxLines);
        const remaining = lines.length - maxLines;

        if (lang) {
          let highlighted;
          try {
            highlighted = hljs.highlight(text, { language: lang }).value;
          } catch {
            highlighted = escapeHtml(text);
          }

          if (remaining > 0) {
            const previewCode = displayLines.join('\n');
            let previewHighlighted;
            try {
              previewHighlighted = hljs.highlight(previewCode, { language: lang }).value;
            } catch {
              previewHighlighted = escapeHtml(previewCode);
            }

            return `<div class="tool-output expandable" onclick="if(window.getSelection().toString())return;this.classList.toggle('expanded')">
              <div class="output-preview"><pre><code class="hljs">${previewHighlighted}</code></pre>
              <div class="expand-hint">... (${remaining} more lines)</div></div>
              <div class="output-full"><pre><code class="hljs">${highlighted}</code></pre></div></div>`;
          }

          return `<div class="tool-output"><pre><code class="hljs">${highlighted}</code></pre></div>`;
        }

        if (remaining > 0) {
          let out = '<div class="tool-output expandable" onclick="if(window.getSelection().toString())return;this.classList.toggle(\'expanded\')">';
          out += '<div class="output-preview">';
          for (const line of displayLines) {
            out += `<div>${escapeHtml(replaceTabs(line))}</div>`;
          }
          out += `<div class="expand-hint">... (${remaining} more lines)</div></div>`;
          out += '<div class="output-full">';
          for (const line of lines) {
            out += `<div>${escapeHtml(replaceTabs(line))}</div>`;
          }
          out += '</div></div>';
          return out;
        }

        let out = '<div class="tool-output">';
        for (const line of displayLines) {
          out += `<div>${escapeHtml(replaceTabs(line))}</div>`;
        }
        out += '</div>';
        return out;
      }

      function renderToolCall(call: ToolCall): string {
        const result = findToolResult(call.id);
        const isError = result?.isError || false;
        const statusClass = result ? (isError ? 'error' : 'success') : 'pending';

        const getResultText = () => {
          if (!result) return '';
          const textBlocks = result.content.filter(c => c.type === 'text');
          return textBlocks.map(c => c.text).join('\n');
        };

        const getResultImages = () => {
          if (!result) return [];
          return result.content.filter(c => c.type === 'image');
        };

        const renderResultImages = () => {
          const images = getResultImages();
          if (images.length === 0) return '';
          return '<div class="tool-images">' +
            images.map(img => `<img src="data:${escapeHtml(img.mimeType || 'image/png')};base64,${escapeHtml(img.data || '')}" class="tool-image" />`).join('') +
            '</div>';
        };

        let html = `<div class="tool-execution ${statusClass}">`;
        const args = call.arguments || {};
        const name = call.name;

        const invalidArg = '<span class="tool-error">[invalid arg]</span>';

        switch (name) {
          case 'bash': {
            const command = str(args.command);
            const cmdDisplay = command === null ? invalidArg : escapeHtml(command || '...');
            html += `<div class="tool-command">$ ${cmdDisplay}</div>`;
            if (result) {
              const output = getResultText().trim();
              if (output) html += formatExpandableOutput(output, 5);
            }
            break;
          }
          case 'read': {
            const filePath = str(args.file_path ?? args.path);
            const offset = num(args.offset);
            const limit = num(args.limit);

            let pathHtml = filePath === null ? invalidArg : escapeHtml(shortenPath(filePath || ''));
            if (filePath !== null) {
              if (offset === null || limit === null) {
                pathHtml += ` ${invalidArg}`;
              } else if (offset !== undefined || limit !== undefined) {
                const startLine = offset ?? 1;
                const endLine = limit !== undefined ? startLine + limit - 1 : '';
                pathHtml += `<span class="line-numbers">:${startLine}${endLine ? '-' + endLine : ''}</span>`;
              }
            }

            html += `<div class="tool-header"><span class="tool-name">read</span> <span class="tool-path">${pathHtml}</span></div>`;
            if (result) {
              html += renderResultImages();
              const output = getResultText();
              const lang = filePath ? getLanguageFromPath(filePath) : null;
              if (output) html += formatExpandableOutput(output, 10, lang);
            }
            break;
          }
          case 'write': {
            const filePath = str(args.file_path ?? args.path);
            const content = str(args.content);

            html += `<div class="tool-header"><span class="tool-name">write</span> <span class="tool-path">${filePath === null ? invalidArg : escapeHtml(shortenPath(filePath || ''))}</span>`;
            if (content !== null && content) {
              const lines = content.split('\n');
              if (lines.length > 10) html += ` <span class="line-count">(${lines.length} lines)</span>`;
            }
            html += '</div>';

            if (content === null) {
              html += `<div class="tool-error">[invalid content arg - expected string]</div>`;
            } else if (content) {
              const lang = filePath ? getLanguageFromPath(filePath) : null;
              html += formatExpandableOutput(content, 10, lang);
            }
            if (result) {
              const output = getResultText().trim();
              if (output) html += `<div class="tool-output"><div>${escapeHtml(output)}</div></div>`;
            }
            break;
          }
          case 'edit': {
            const filePath = str(args.file_path ?? args.path);
            html += `<div class="tool-header"><span class="tool-name">edit</span> <span class="tool-path">${filePath === null ? invalidArg : escapeHtml(shortenPath(filePath || ''))}</span></div>`;

            if (result?.details?.diff) {
              const diffLines = result.details.diff.split('\n');
              html += '<div class="tool-diff">';
              for (const line of diffLines) {
                const cls = line.match(/^\+/) ? 'diff-added' : line.match(/^-/) ? 'diff-removed' : 'diff-context';
                html += `<div class="${cls}">${escapeHtml(replaceTabs(line))}</div>`;
              }
              html += '</div>';
            } else if (result) {
              const output = getResultText().trim();
              if (output) html += `<div class="tool-output"><pre>${escapeHtml(output)}</pre></div>`;
            }
            break;
          }
          case 'ls': {
            const dirPath = str(args.path);
            const limit = num(args.limit);

            let pathHtml = dirPath === null ? invalidArg : escapeHtml(shortenPath(dirPath || '.'));
            if (limit === null) {
              pathHtml += ` ${invalidArg}`;
            } else if (limit !== undefined) {
              pathHtml += ` <span class="line-count">(limit ${escapeHtml(String(limit))})</span>`;
            }

            html += `<div class="tool-header"><span class="tool-name">ls</span> <span class="tool-path">${pathHtml}</span></div>`;
            if (result) {
              const output = getResultText().trim();
              if (output) html += formatExpandableOutput(output, 20);
            }
            break;
          }
          default:
            html += `<div class="tool-header"><span class="tool-name">${escapeHtml(name)}</span></div>`;
            html += `<div class="tool-output"><pre>${escapeHtml(JSON.stringify(args, null, 2))}</pre></div>`;
            if (result) {
              const output = getResultText();
              if (output) html += formatExpandableOutput(output, 10);
            }
        }

        html += '</div>';
        return html;
      }

      window.downloadSessionJson = function(): void {
        const lines: string[] = [];
        if (header) {
          lines.push(JSON.stringify(header));
        }
        for (const entry of entries) {
          lines.push(JSON.stringify(entry));
        }
        const jsonlContent = lines.join('\n');

        const blob = new Blob([jsonlContent], { type: 'application/x-ndjson' });
        const url = URL.createObjectURL(blob);
        const a = document.createElement('a');
        a.href = url;
        a.download = `${header?.id || 'session'}.jsonl`;
        document.body.appendChild(a);
        a.click();
        document.body.removeChild(a);
        URL.revokeObjectURL(url);
      }

      function buildShareUrl(entryId: string): string {
        const baseUrlMeta = document.querySelector<HTMLMetaElement>('meta[name="pi-share-base-url"]');
        const baseUrl = baseUrlMeta ? baseUrlMeta.content : window.location.href.split('?')[0];

        const url = new URL(window.location.href);
        const gistId = Array.from(url.searchParams.keys()).find(k => !url.searchParams.get(k));

        const params = new URLSearchParams();
        params.set('leafId', currentLeafId);
        params.set('targetId', entryId);

        if (baseUrlMeta) {
          return `${baseUrl}&${params.toString()}`;
        }

        url.search = gistId ? `?${gistId}&${params.toString()}` : `?${params.toString()}`;
        return url.toString();
      }

      async function copyToClipboard(text: string, button: HTMLElement): Promise<void> {
        let success = false;
        try {
          if (navigator.clipboard && navigator.clipboard.writeText) {
            await navigator.clipboard.writeText(text);
            success = true;
          }
        } catch (err) {
        }

        if (!success) {
          try {
            const textarea = document.createElement('textarea');
            textarea.value = text;
            textarea.style.position = 'fixed';
            textarea.style.opacity = '0';
            document.body.appendChild(textarea);
            textarea.select();
            success = document.execCommand('copy');
            document.body.removeChild(textarea);
          } catch (err) {
            console.error('Failed to copy:', err);
          }
        }

        if (success && button) {
          const originalHtml = button.innerHTML;
          button.innerHTML = '✓';
          button.classList.add('copied');
          setTimeout(() => {
            button.innerHTML = originalHtml;
            button.classList.remove('copied');
          }, 1500);
        }
      }

      function renderCopyLinkButton(entryId: string): string {
        return `<button class="copy-link-btn" data-entry-id="${escapeHtml(entryId)}" title="Copy link to this message">
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
            <path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/>
            <path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/>
          </svg>
        </button>`;
      }

      function renderEntry(entry: SessionEntry): string {
        const ts = formatTimestamp(entry.timestamp);
        const tsHtml = ts ? `<div class="message-timestamp">${ts}</div>` : '';
        const entryDomId = `entry-${escapeHtml(entry.id)}`;
        const copyBtnHtml = renderCopyLinkButton(entry.id);

        if (entry.type === 'message') {
          const info = messageInfo(entry);
          switch (info?.kind) {
            case 'user': {
              const userMsg = info.message;
              const content = userMsg.content;
              const text = typeof content === 'string' ? content :
                content.filter(c => c.type === 'text').map(c => c.text).join('\n');
              const skillBlock = parseSkillBlock(text);

              if (skillBlock) {
                const hasUserContent = skillBlock.userMessage || imageBlocksOf(userMsg).length > 0;
                let html = `<div class="skill-user-entry" id="${entryDomId}">${copyBtnHtml}${tsHtml}`;

                html += `<div class="skill-invocation" onclick="if(window.getSelection().toString())return;this.classList.toggle('expanded')">
                  <div class="skill-invocation-label">[skill] ${escapeHtml(skillBlock.name)}</div>
                  <div class="skill-invocation-collapsed">${escapeHtml(skillBlock.name)} (click to expand)</div>
                  <div class="skill-invocation-content markdown-content">${safeMarkedParse(skillBlock.content)}</div>
                </div>`;

                if (hasUserContent) {
                  html += '<div class="user-message">';
                  html += renderMessageImages(imageBlocksOf(userMsg));
                  if (skillBlock.userMessage) {
                    html += `<div class="markdown-content">${safeMarkedParse(skillBlock.userMessage)}</div>`;
                  }
                  html += '</div>';
                }

                html += '</div>';
                return html;
              }

              let html = `<div class="user-message" id="${entryDomId}">${copyBtnHtml}${tsHtml}`;

              html += renderMessageImages(imageBlocksOf(userMsg));

              if (text.trim()) {
                html += `<div class="markdown-content">${safeMarkedParse(text)}</div>`;
              }
              html += '</div>';
              return html;
            }

            case 'assistant': {
              let html = `<div class="assistant-message" id="${entryDomId}">${copyBtnHtml}${tsHtml}`;
              const assistantMsg = info.message;
              const blocks = blocksOf(assistantMsg);

              for (const block of blocks) {
                if (block.type === 'text' && block.text.trim()) {
                  html += `<div class="assistant-text markdown-content">${safeMarkedParse(block.text)}</div>`;
                } else if (block.type === 'thinking' && block.thinking.trim()) {
                  html += `<div class="thinking-block">
                    <div class="thinking-text">${escapeHtml(block.thinking)}</div>
                    <div class="thinking-collapsed">Thinking ...</div>
                  </div>`;
                }
              }

              for (const block of blocks) {
                if (block.type === 'toolCall') {
                  html += renderToolCall(block);
                }
              }

              if (assistantMsg.stopReason === 'aborted') {
                html += '<div class="error-text">Aborted</div>';
              } else if (assistantMsg.stopReason === 'error') {
                html += `<div class="error-text">Error: ${escapeHtml(assistantMsg.errorMessage || 'Unknown error')}</div>`;
              }

              html += '</div>';
              return html;
            }

            case 'bash': {
              const bashMsg = info.message;
              const failed = bashMsg.exitCode !== undefined && bashMsg.exitCode !== 0;
              const isError = bashMsg.cancelled || failed;
              let html = `<div class="tool-execution ${isError ? 'error' : 'success'}" id="${entryDomId}">${tsHtml}`;
              html += `<div class="tool-command">$ ${escapeHtml(bashMsg.command)}</div>`;
              if (bashMsg.output) html += formatExpandableOutput(bashMsg.output, 10);
              if (bashMsg.cancelled) {
                html += '<div style="color: var(--warning)">(cancelled)</div>';
              } else if (failed) {
                html += `<div style="color: var(--error)">(exit ${bashMsg.exitCode})</div>`;
              }
              html += '</div>';
              return html;
            }

            case 'toolResult':
              return '';

            case 'other':
            case undefined:
              break;
          }
        }

        if (entry.type === 'model_change') {
          return `<div class="model-change" id="${entryDomId}">${tsHtml}Switched to model: <span class="model-name">${escapeHtml(entry.provider)}/${escapeHtml(entry.modelId)}</span></div>`;
        }

        if (entry.type === 'compaction') {
          return `<div class="compaction" id="${entryDomId}" onclick="if(window.getSelection().toString())return;this.classList.toggle('expanded')">
            <div class="compaction-label">[compaction]</div>
            <div class="compaction-collapsed">Compacted from ${entry.tokensBefore.toLocaleString()} tokens</div>
            <div class="compaction-content"><strong>Compacted from ${entry.tokensBefore.toLocaleString()} tokens</strong>\n\n${escapeHtml(entry.summary)}</div>
          </div>`;
        }

        if (entry.type === 'branch_summary') {
          return `<div class="branch-summary" id="${entryDomId}">${tsHtml}
            <div class="branch-summary-header">Branch Summary</div>
            <div class="markdown-content">${safeMarkedParse(entry.summary)}</div>
          </div>`;
        }

        if (entry.type === 'custom_message' && entry.display) {
          return `<div class="hook-message" id="${entryDomId}">${tsHtml}
            <div class="hook-type">[${escapeHtml(entry.customType)}]</div>
            <div class="markdown-content">${safeMarkedParse(extractContent(entry.content))}</div>
          </div>`;
        }

        return '';
      }

      function blocksOf(msg: AssistantMessage): readonly AssistantContentBlock[] {
        return Array.isArray(msg.content) ? msg.content : [];
      }

      function imageBlocksOf(msg: UserMessage): readonly ImageContent[] {
        const { content } = msg;
        return Array.isArray(content) ? content.filter(c => c.type === 'image') : [];
      }

      function renderMessageImages(images: readonly ImageContent[]): string {
        if (images.length === 0) return '';
        let html = '<div class="message-images">';
        for (const img of images) {
          html += `<img src="data:${escapeHtml(img.mimeType || 'image/png')};base64,${escapeHtml(img.data || '')}" class="message-image" />`;
        }
        html += '</div>';
        return html;
      }


      function computeStats(entryList: SessionEntry[]) {
        let userMessages = 0, assistantMessages = 0, toolResults = 0;
        let customMessages = 0, compactions = 0, branchSummaries = 0, toolCalls = 0;
        const tokens = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 };
        const cost = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0 };
        const models = new Set<string>();

        for (const entry of entryList) {
          if (entry.type === 'message') {
            const info = messageInfo(entry);
            switch (info?.kind) {
              case 'user':
                userMessages++;
                break;
              case 'assistant': {
                const msg = info.message;
                assistantMessages++;
                if (msg.model) models.add(msg.provider ? `${msg.provider}/${msg.model}` : msg.model);
                if (msg.usage) {
                  tokens.input += msg.usage.input || 0;
                  tokens.output += msg.usage.output || 0;
                  tokens.cacheRead += msg.usage.cacheRead || 0;
                  tokens.cacheWrite += msg.usage.cacheWrite || 0;
                  if (msg.usage.cost) {
                    cost.input += msg.usage.cost.input || 0;
                    cost.output += msg.usage.cost.output || 0;
                    cost.cacheRead += msg.usage.cost.cacheRead || 0;
                    cost.cacheWrite += msg.usage.cost.cacheWrite || 0;
                  }
                }
                toolCalls += blocksOf(msg).filter(c => c.type === 'toolCall').length;
                break;
              }
              case 'toolResult':
                toolResults++;
                break;
              case 'bash':
              case 'other':
              case undefined:
                break;
            }
          } else if (entry.type === 'compaction') {
            compactions++;
          } else if (entry.type === 'branch_summary') {
            branchSummaries++;
          } else if (entry.type === 'custom_message') {
            customMessages++;
          }
        }

        return { userMessages, assistantMessages, toolResults, customMessages, compactions, branchSummaries, toolCalls, tokens, cost, models: Array.from(models) };
      }

      const globalStats = computeStats(entries);

      function renderHeader(): string {
        const totalCost = globalStats.cost.input + globalStats.cost.output + globalStats.cost.cacheRead + globalStats.cost.cacheWrite;

        const tokenParts: string[] = [];
        if (globalStats.tokens.input) tokenParts.push(`↑${formatTokens(globalStats.tokens.input)}`);
        if (globalStats.tokens.output) tokenParts.push(`↓${formatTokens(globalStats.tokens.output)}`);
        if (globalStats.tokens.cacheRead) tokenParts.push(`R${formatTokens(globalStats.tokens.cacheRead)}`);
        if (globalStats.tokens.cacheWrite) tokenParts.push(`W${formatTokens(globalStats.tokens.cacheWrite)}`);

        const msgParts: string[] = [];
        if (globalStats.userMessages) msgParts.push(`${globalStats.userMessages} user`);
        if (globalStats.assistantMessages) msgParts.push(`${globalStats.assistantMessages} assistant`);
        if (globalStats.toolResults) msgParts.push(`${globalStats.toolResults} tool results`);
        if (globalStats.customMessages) msgParts.push(`${globalStats.customMessages} custom`);
        if (globalStats.compactions) msgParts.push(`${globalStats.compactions} compactions`);
        if (globalStats.branchSummaries) msgParts.push(`${globalStats.branchSummaries} branch summaries`);

        let html = `
          <div class="header">
            <h1>Session: ${escapeHtml(header?.id || 'unknown')}</h1>
            <div class="help-bar">
              <span class="help-hint">T toggle thinking · O toggle tools</span>
              <div class="help-actions">
                <button type="button" class="header-toggle-btn" data-action="toggle-thinking" title="Toggle thinking (T)">Toggle thinking</button>
                <button type="button" class="header-toggle-btn" data-action="toggle-tools" title="Toggle tools (O)">Toggle tools</button>
                <button type="button" class="download-json-btn" onclick="downloadSessionJson()" title="Download session as JSONL">↓ JSONL</button>
              </div>
            </div>
            <div class="header-info">
              <div class="info-item"><span class="info-label">Date:</span><span class="info-value">${header?.timestamp ? new Date(header.timestamp).toLocaleString() : 'unknown'}</span></div>
              <div class="info-item"><span class="info-label">Models:</span><span class="info-value">${escapeHtml(globalStats.models.join(', ') || 'unknown')}</span></div>
              <div class="info-item"><span class="info-label">Messages:</span><span class="info-value">${msgParts.join(', ') || '0'}</span></div>
              <div class="info-item"><span class="info-label">Tool Calls:</span><span class="info-value">${globalStats.toolCalls}</span></div>
              <div class="info-item"><span class="info-label">Tokens:</span><span class="info-value">${tokenParts.join(' ') || '0'}</span></div>
              <div class="info-item"><span class="info-label">Cost:</span><span class="info-value">$${totalCost.toFixed(3)}</span></div>
            </div>
          </div>`;

        if (systemPrompt) {
          const lines = systemPrompt.split('\n');
          const previewLines = 10;
          if (lines.length > previewLines) {
            const preview = lines.slice(0, previewLines).join('\n');
            const remaining = lines.length - previewLines;
            html += `<div class="system-prompt expandable" onclick="if(window.getSelection().toString())return;this.classList.toggle('expanded')">
              <div class="system-prompt-header">System Prompt</div>
              <div class="system-prompt-preview">${escapeHtml(preview)}</div>
              <div class="system-prompt-expand-hint">... (${remaining} more lines, click to expand)</div>
              <div class="system-prompt-full">${escapeHtml(systemPrompt)}</div>
            </div>`;
          } else {
            html += `<div class="system-prompt">
              <div class="system-prompt-header">System Prompt</div>
              <div class="system-prompt-full" style="display: block">${escapeHtml(systemPrompt)}</div>
            </div>`;
          }
        }

        if (tools && tools.length > 0) {
          html += `<div class="tools-list">
            <div class="tools-header">Available Tools</div>
            <div class="tools-content">
              ${tools.map(t => {
                const hasParams = t.parameters && typeof t.parameters === 'object' && t.parameters.properties && Object.keys(t.parameters.properties).length > 0;
                if (!hasParams) {
                  return `<div class="tool-item"><span class="tool-item-name">${escapeHtml(t.name)}</span> - <span class="tool-item-desc">${escapeHtml(t.description)}</span></div>`;
                }
                const params = t.parameters;
                const properties = params.properties;
                const required = params.required || [];
                let paramsHtml = '';
                for (const [name, prop] of Object.entries(properties)) {
                  const isRequired = required.includes(name);
                  const typeStr = (Array.isArray(prop.type) ? prop.type.join(' | ') : prop.type) || 'any';
                  const reqLabel = isRequired ? '<span class="tool-param-required">required</span>' : '<span class="tool-param-optional">optional</span>';
                  paramsHtml += `<div class="tool-param"><span class="tool-param-name">${escapeHtml(name)}</span> <span class="tool-param-type">${escapeHtml(typeStr)}</span> ${reqLabel}`;
                  if (prop.description) {
                    paramsHtml += `<div class="tool-param-desc">${escapeHtml(prop.description)}</div>`;
                  }
                  paramsHtml += `</div>`;
                }
                return `<div class="tool-item" onclick="if(window.getSelection().toString())return;this.classList.toggle('params-expanded')"><span class="tool-item-name">${escapeHtml(t.name)}</span> - <span class="tool-item-desc">${escapeHtml(t.description)}</span> <span class="tool-params-hint"></span><div class="tool-params-content">${paramsHtml}</div></div>`;
              }).join('')}
            </div>
          </div>`;
        }

        return html;
      }
      const entryCache: KeyedMap<string, Node> = new Map<string, Node, 'keyed'>();

      function renderEntryToNode(entry: SessionEntry): Node | null {
        if (entryCache.has(entry.id)) {
          return entryCache.get(entry.id).cloneNode(true);
        }

        const html = renderEntry(entry);
        if (!html) return null;

        const template = document.createElement('template');
        template.innerHTML = html;
        const node = template.content.firstElementChild;

        if (node) {
          entryCache.set(entry.id, node.cloneNode(true));
        }
        return node;
      }

      function navigateTo(targetId: string | null, scrollMode: ScrollMode = 'target', scrollToEntryId: string | null = null): void {
        currentLeafId = targetId;
        currentTargetId = scrollToEntryId || targetId;
        const path = getPath(targetId);

        renderTree();

        document.getElementById('header-container').innerHTML = renderHeader();
        attachHeaderHandlers();

        const messagesEl = document.getElementById('messages');
        const fragment = document.createDocumentFragment();

        for (const entry of path) {
          const node = renderEntryToNode(entry);
          if (node) {
            fragment.appendChild(node);
          }
        }

        messagesEl.innerHTML = '';
        messagesEl.appendChild(fragment);

        messagesEl.querySelectorAll<CopyLinkButton>('.copy-link-btn').forEach(btn => {
          btn.addEventListener('click', (e) => {
            e.stopPropagation();
            const entryId = btn.dataset.entryId;
            const shareUrl = buildShareUrl(entryId);
            copyToClipboard(shareUrl, btn);
          });
        });

        setTimeout(() => {
          const content = document.getElementById('content');
          if (scrollMode === 'bottom') {
            content.scrollTop = content.scrollHeight;
          } else if (scrollMode === 'target') {
            const scrollTargetId = scrollToEntryId || targetId;
            const targetEl = document.getElementById(`entry-${scrollTargetId}`);
            if (targetEl) {
              targetEl.scrollIntoView({ block: 'center' });
              if (scrollToEntryId) {
                targetEl.classList.add('highlight');
                setTimeout(() => targetEl.classList.remove('highlight'), 2000);
              }
            }
          }
        }, 0);
      }
      const strictStrikethroughRegex = /^(~~)(?=[^\s~])((?:\\.|[^\\])*?(?:\\.|[^\s~\\]))\1(?=[^~]|$)/;

      marked.use({
        breaks: true,
        gfm: true,
        tokenizer: {
          html() {
            return undefined;
          },
          tag() {
            return undefined;
          },
          del(src) {
            const match = strictStrikethroughRegex.exec(src);
            if (!match) return undefined;
            return {
              type: 'del',
              raw: match[0],
              text: match[2],
              tokens: this.lexer.inlineTokens(match[2])
            };
          }
        },
        renderer: {
          link(token) {
            const href = (token.href || '').trim();
            if (/^\s*(javascript|vbscript|data):/i.test(href)) {
              return this.parser.parseInline(token.tokens);
            }
            let out = '<a href="' + escapeHtml(href) + '"';
            if (token.title) {
              out += ' title="' + escapeHtml(token.title) + '"';
            }
            out += '>' + this.parser.parseInline(token.tokens) + '</a>';
            return out;
          },
          image(token) {
            const href = (token.href || '').trim();
            if (/^\s*(javascript|vbscript|data):/i.test(href)) {
              return escapeHtml(token.text || '');
            }
            let out = '<img src="' + escapeHtml(href) + '" alt="' + escapeHtml(token.text || '') + '"';
            if (token.title) {
              out += ' title="' + escapeHtml(token.title) + '"';
            }
            out += '>';
            return out;
          },
          code(token) {
            const code = token.text;
            const lang = token.lang;
            let highlighted;
            if (lang && hljs.getLanguage(lang)) {
              try {
                highlighted = hljs.highlight(code, { language: lang }).value;
              } catch {
                highlighted = escapeHtml(code);
              }
            } else {
              try {
                highlighted = hljs.highlightAuto(code).value;
              } catch {
                highlighted = escapeHtml(code);
              }
            }
            return `<pre><code class="hljs">${highlighted}</code></pre>`;
          },
          codespan(token) {
            return `<code>${escapeHtml(token.text)}</code>`;
          }
        }
      });

      function safeMarkedParse(text: string): string {
        return marked.parse(text);
      }

      const searchInput = document.getElementById('tree-search');
      searchInput.addEventListener('input', (e) => {
        searchQuery = e.target.value;
        forceTreeRerender();
      });

      document.querySelectorAll<FilterButton>('.filter-btn').forEach(btn => {
        btn.addEventListener('click', () => {
          document.querySelectorAll('.filter-btn').forEach(b => b.classList.remove('active'));
          btn.classList.add('active');
          filterMode = btn.dataset.filter;
          forceTreeRerender();
        });
      });

      const sidebar = document.getElementById('sidebar');
      const overlay = document.getElementById('sidebar-overlay');
      const hamburger = document.getElementById('hamburger');
      const sidebarResizer = document.getElementById('sidebar-resizer');
      const SIDEBAR_WIDTH_STORAGE_KEY = 'pi-share:v1:sidebar-width';
      const MIN_CONTENT_WIDTH = 320;

      function isMobileLayout(): boolean {
        return window.matchMedia('(max-width: 900px)').matches;
      }

      function getSidebarBounds(): { minWidth: number; maxWidth: number } {
        const rootStyles = getComputedStyle(document.documentElement);
        const minWidth = parseFloat(rootStyles.getPropertyValue('--sidebar-min-width')) || 240;
        const maxWidth = parseFloat(rootStyles.getPropertyValue('--sidebar-max-width')) || 720;
        const viewportMaxWidth = window.innerWidth - MIN_CONTENT_WIDTH;
        return {
          minWidth,
          maxWidth: Math.max(minWidth, Math.min(maxWidth, viewportMaxWidth))
        };
      }

      function clampSidebarWidth(width: number): number {
        const { minWidth, maxWidth } = getSidebarBounds();
        return Math.max(minWidth, Math.min(maxWidth, width));
      }

      function applySidebarWidth(width: number): void {
        document.documentElement.style.setProperty('--sidebar-width', `${Math.round(clampSidebarWidth(width))}px`);
      }

      function loadSidebarWidth(): number | null {
        try {
          const raw = localStorage.getItem(SIDEBAR_WIDTH_STORAGE_KEY);
          if (raw === null) return null;
          const width = Number(raw);
          return Number.isFinite(width) ? width : null;
        } catch {
          return null;
        }
      }

      function saveSidebarWidth(width: number): void {
        try {
          localStorage.setItem(SIDEBAR_WIDTH_STORAGE_KEY, String(Math.round(clampSidebarWidth(width))));
        } catch {
        }
      }

      function setupSidebarResize(): void {
        const savedWidth = loadSidebarWidth();
        if (savedWidth !== null) {
          applySidebarWidth(savedWidth);
        }

        if (!sidebarResizer) return;

        let cleanupDrag: ((pointerId: number) => void) | null = null;

        const stopDrag = (pointerId: number): void => {
          if (cleanupDrag) {
            cleanupDrag(pointerId);
            cleanupDrag = null;
          }
        };

        sidebarResizer.addEventListener('pointerdown', (e) => {
          if (isMobileLayout()) return;

          e.preventDefault();
          const startX = e.clientX;
          const startWidth = sidebar.getBoundingClientRect().width;
          document.body.classList.add('sidebar-resizing');
          sidebarResizer.setPointerCapture?.(e.pointerId);

          const onPointerMove = (event: PointerEvent): void => {
            applySidebarWidth(startWidth + (event.clientX - startX));
          };

          cleanupDrag = (pointerIdToRelease: number): void => {
            document.body.classList.remove('sidebar-resizing');
            sidebarResizer.releasePointerCapture?.(pointerIdToRelease);
            window.removeEventListener('pointermove', onPointerMove);
            window.removeEventListener('pointerup', onPointerUp);
            window.removeEventListener('pointercancel', onPointerCancel);
            saveSidebarWidth(sidebar.getBoundingClientRect().width);
          };

          const onPointerUp = (event: PointerEvent): void => stopDrag(event.pointerId);
          const onPointerCancel = (event: PointerEvent): void => stopDrag(event.pointerId);

          window.addEventListener('pointermove', onPointerMove);
          window.addEventListener('pointerup', onPointerUp);
          window.addEventListener('pointercancel', onPointerCancel);
        });

        sidebarResizer.addEventListener('dblclick', () => {
          if (isMobileLayout()) return;
          applySidebarWidth(400);
          saveSidebarWidth(400);
        });

        window.addEventListener('resize', () => {
          if (isMobileLayout()) return;
          applySidebarWidth(sidebar.getBoundingClientRect().width);
        });
      }

      setupSidebarResize();

      hamburger.addEventListener('click', () => {
        sidebar.classList.add('open');
        overlay.classList.add('open');
        hamburger.style.display = 'none';
      });

      const closeSidebar = (): void => {
        sidebar.classList.remove('open');
        overlay.classList.remove('open');
        hamburger.style.display = '';
      };

      overlay.addEventListener('click', closeSidebar);
      document.getElementById('sidebar-close').addEventListener('click', closeSidebar);

      let thinkingExpanded = true;
      let toolOutputsExpanded = false;

      const toggleThinking = (): void => {
        thinkingExpanded = !thinkingExpanded;
        document.querySelectorAll<HTMLElement>('.thinking-text').forEach(el => {
          el.style.display = thinkingExpanded ? '' : 'none';
        });
        document.querySelectorAll<HTMLElement>('.thinking-collapsed').forEach(el => {
          el.style.display = thinkingExpanded ? 'none' : 'block';
        });
      };

      const toggleToolOutputs = (): void => {
        toolOutputsExpanded = !toolOutputsExpanded;
        document.querySelectorAll('.tool-output.expandable').forEach(el => {
          el.classList.toggle('expanded', toolOutputsExpanded);
        });
        document.querySelectorAll('.compaction').forEach(el => {
          el.classList.toggle('expanded', toolOutputsExpanded);
        });
        document.querySelectorAll('.skill-invocation').forEach(el => {
          el.classList.toggle('expanded', toolOutputsExpanded);
        });
      };

      const attachHeaderHandlers = (): void => {
        document.querySelector('[data-action="toggle-thinking"]')?.addEventListener('click', toggleThinking);
        document.querySelector('[data-action="toggle-tools"]')?.addEventListener('click', toggleToolOutputs);
      };

      const isEditableTarget = (element: FocusedElement | null): boolean => {
        if (!element) return false;
        const tagName = element.tagName;
        if (tagName === 'INPUT' || tagName === 'TEXTAREA' || tagName === 'SELECT' || tagName === 'BUTTON') {
          return true;
        }
        return element.isContentEditable || Boolean(element.closest?.('[contenteditable="true"]'));
      };

      document.addEventListener('keydown', (e) => {
        if (e.key === 'Escape') {
          searchInput.value = '';
          searchQuery = '';
          treeRendered = false;
          navigateTo(leafId, 'bottom');
        }

        if (isEditableTarget(document.activeElement)) {
          return;
        }

        const key = e.key.toLowerCase();
        if (key === 't') {
          e.preventDefault();
          toggleThinking();
        } else if (key === 'o') {
          e.preventDefault();
          toggleToolOutputs();
        }
      });

      if (leafId) {
        if (urlTargetId && byId.has(urlTargetId)) {
          navigateTo(leafId, 'target', urlTargetId);
        } else {
          navigateTo(leafId, 'none');
        }
      } else if (entries.length > 0) {
        navigateTo(entries[entries.length - 1].id, 'none');
      }
    })();
