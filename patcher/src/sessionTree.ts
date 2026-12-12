export interface TreeRow {
  sessionId: string;
  sourcePath: string;
  providerId: string;
  indexOnly: boolean;
  lastActiveAt: number | null;
  forkParentId: string | null;
  subagent: { parentId: string | null; rootId: string | null } | null;
}

export interface Family<T> {
  root: T;
  lastActiveAt: number | null;
  // Descendants in display order, depth 1 for direct children
  members: { row: T; depth: number }[];
}

// Rows in the same store share the directory of their source file
function idKey(row: TreeRow, id: string): string {
  const path = row.sourcePath;
  const directory = path.slice(0, Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\')));
  return row.providerId + '\n' + directory + '\n' + id.toLowerCase();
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
  // Fork links are for navigation only and never join subagent families
  const forks = new Map<T, T[]>();
  function addChild(links: Map<T, T[]>, parent: T, child: T) {
    const siblings = links.get(parent);
    if (siblings) siblings.push(child);
    else links.set(parent, [child]);
  }
  function forkParentOf(row: T) {
    const id = row.forkParentId;
    if (!id || id.toLowerCase() === row.sessionId.toLowerCase()) return null;
    return { id, session: byId.get(idKey(row, id)) };
  }
  const roots = new Map<T, T>();
  const rootOf = (row: T): T => {
    let root = row;
    for (let next = roots.get(root); next; next = roots.get(root)) root = next;
    // Compress root paths without altering display parents in owner
    for (let next = roots.get(row); next && next !== root; next = roots.get(row)) {
      roots.set(row, root);
      row = next;
    }
    return root;
  };
  for (const row of rows) {
    const source = forkParentOf(row)?.session;
    if (source) addChild(forks, source, row);
    const agent = row.subagent;
    if (!agent) continue;
    for (const id of [agent.parentId, agent.rootId]) {
      const found = id ? byId.get(idKey(row, id)) : undefined;
      // Skip links that would close a cycle
      if (!found) continue;
      const root = rootOf(found);
      if (root !== row) {
        owner.set(row, found);
        roots.set(row, root);
        addChild(children, found, row);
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
  const forksOf = (row: T): readonly T[] => forks.get(row) ?? [];

  function families(matches: ReadonlySet<T>): Family<T>[] {
    const visible = new Set<T>();
    for (const match of matches) {
      for (let row: T | undefined = match; row && !visible.has(row); row = owner.get(row)) {
        visible.add(row);
      }
    }
    const byRoot = new Map<T, Family<T>>();
    for (const row of rows) {
      if (!visible.has(row)) continue;
      const root = rootOf(row);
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

  return { ownerOf, childrenOf, forkParentOf, forksOf, families };
}

// Stable tone index for an agent name
export function agentTone(name: string | null, tones = 4): number {
  if (!name) return 0;
  let hash = 0;
  for (const char of name.toLowerCase()) hash = (hash * 31 + char.codePointAt(0)!) >>> 0;
  return hash % tones;
}
