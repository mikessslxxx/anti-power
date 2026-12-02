export interface TreeRow {
  sessionId: string;
  sourcePath: string;
  providerId: string;
  indexOnly: boolean;
  lastActiveAt: number | null;
  subagent: { parentId: string | null; rootId: string | null } | null;
}

export interface Family<T> {
  root: T;
  lastActiveAt: number | null;
  // Descendants in display order, depth 1 for direct children
  members: { row: T; depth: number }[];
}

// Rows in the same store share the directory of their source file
export function storeKey(row: TreeRow): string {
  const path = row.sourcePath;
  return row.providerId + '\n' + path.slice(0, Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\')));
}

function idKey(row: TreeRow, id: string): string {
  return storeKey(row) + '\n' + id.toLowerCase();
}

// Resolve session relationships within each store (rows sorted newest first)
export function buildSessionTree<T extends TreeRow>(rows: T[]) {
  const byId = new Map<string, T>();
  for (const row of rows) {
    const key = idKey(row, row.sessionId);
    const known = byId.get(key);
    if (!known || (known.indexOnly && !row.indexOnly)) byId.set(key, row);
  }
  const owner = new Map<T, T>();
  const children = new Map<T, T[]>();
  const rootOf = (row: T): T => {
    let current = row;
    for (let next = owner.get(current); next; next = owner.get(current)) current = next;
    return current;
  };
  for (const row of rows) {
    const agent = row.subagent;
    if (!agent) continue;
    for (const id of [agent.parentId, agent.rootId]) {
      const found = id ? byId.get(idKey(row, id)) : undefined;
      // Skip links that would close a cycle
      if (found && rootOf(found) !== row) {
        owner.set(row, found);
        const siblings = children.get(found);
        if (siblings) siblings.push(row);
        else children.set(found, [row]);
        break;
      }
    }
  }
  function ownerOf(row: T) {
    if (!row.subagent) return null;
    const { parentId, rootId } = row.subagent;
    const session = owner.get(row);
    const isParent = !!parentId && (!session || session.sessionId.toLowerCase() === parentId.toLowerCase());
    const id = isParent ? parentId : rootId;
    return id ? { id, session, isParent } : null;
  }

  const childrenOf = (row: T): readonly T[] => children.get(row) ?? [];

  function families(matches: ReadonlySet<T>): Family<T>[] {
    const visible = new Set<T>();
    for (const match of matches) {
      for (let row: T | undefined = match; row && !visible.has(row); row = owner.get(row)) {
        visible.add(row);
      }
    }
    const byRoot = new Map<T, Family<T>>();
    const roots = new Map<T, T>();
    for (const row of rows) {
      if (!visible.has(row)) continue;
      let ancestor = row;
      const path: T[] = [];
      for (let parent = owner.get(ancestor); parent && !roots.has(ancestor); parent = owner.get(ancestor)) {
        path.push(ancestor);
        ancestor = parent;
      }
      const root = roots.get(ancestor) ?? ancestor;
      for (const member of path) roots.set(member, root);
      // The first visible row is the family's most recent activity
      if (!byRoot.has(root)) byRoot.set(root, { root, lastActiveAt: row.lastActiveAt, members: [] });
    }
    for (const family of byRoot.values()) {
      const stack: Family<T>['members'] = [];
      function pushChildren(parent: T, depth: number) {
        const siblings = childrenOf(parent);
        for (let i = siblings.length - 1; i >= 0; i--) {
          const row = siblings[i];
          if (visible.has(row)) stack.push({ row, depth });
        }
      }
      pushChildren(family.root, 1);
      for (let member = stack.pop(); member; member = stack.pop()) {
        family.members.push(member);
        pushChildren(member.row, member.depth + 1);
      }
    }
    return [...byRoot.values()];
  }

  return { ownerOf, childrenOf, families };
}

// Stable tone index for an agent name
export function agentTone(name: string | null, tones = 4): number {
  if (!name) return 0;
  let hash = 0;
  for (const char of name.toLowerCase()) hash = (hash * 31 + char.codePointAt(0)!) >>> 0;
  return hash % tones;
}
