import { readFileSync } from 'node:fs';

// Split simple pipelines without expanding shell input
function* stages(line) {
  let words = [], word = '', quote = '', redirected = false;
  const flush = () => {
    if (word) words.push(word);
    word = '';
  };
  for (let i = 0; i < line.length; i++) {
    const c = line[i];
    if (c === '\\' && quote !== "'" && i + 1 < line.length) {
      const next = line[++i];
      if (next !== '\n') word += next;
    } else if (quote) {
      if (c === quote) quote = '';
      else word += c;
    } else if (c === '"' || c === "'") {
      quote = c;
    } else if (c === '#' && !word) {
      while (i + 1 < line.length && line[i + 1] !== '\n') i++;
    } else if (line.startsWith('2>&1', i) && !word) {
      i += 3;
    } else if (c === '>' && line[i + 1] !== '&') {
      if (!/^\d+$/.test(word) || word === '1') redirected = true;
      flush();
      if (line[i + 1] === '>') i++;
    } else if ('|;&()\n'.includes(c)) {
      flush();
      const pipe = c === '|' && line[i + 1] !== '|';
      if (['||', '&&', '|&'].includes(line.slice(i, i + 2))) i++;
      if (c === '\n' && !words.length) continue;
      yield { words, pipe, redirected };
      words = [];
      redirected = false;
    } else if (/\s/.test(c)) {
      flush();
    } else {
      word += c;
    }
  }
  flush();
  yield { words, pipe: false, redirected };
}

function command(words) {
  let i = 0;
  while (/^(?:command|env|sudo|time|[A-Za-z_]\w*=.*)$/.test(words[i])) i++;
  return [words[i]?.split('/').pop().replace(/\.exe$/i, ''), words.slice(i + 1)];
}

function boundedPreview(columns, filesize) {
  const size = /^([1-9]\d*)([KM]?)$/i.exec(filesize);
  if (!size || !/^[1-9]\d*$/.test(columns) || Number(columns) > 1000) return false;
  const scale = { '': 1, K: 1024, M: 1024 * 1024 }[size[2].toUpperCase()];
  return Number(size[1]) * scale <= 2 * 1024 * 1024;
}

function riskySearch(args, rg) {
  let options = true, pattern = false, columns, filesize;
  const paths = [];
  for (let i = 0; i < args.length; i++) {
    const arg = args[i];
    if (!options || !arg.startsWith('-')) {
      if (pattern) paths.push(arg);
      pattern = true;
    } else if (arg === '--') {
      options = false;
    } else if (/^(?:-[ef]|--(?:regexp|file)(?:=|$))/.test(arg)) {
      if (/^-(?:e|f|-regexp|-file)$/.test(arg)) i++;
      pattern = true;
    } else if (/^(?:-M|--max-columns)(?:=|$)/.test(arg)) {
      columns = arg.split('=')[1] ?? args[++i];
    } else if (/^--max-filesize(?:=|$)/.test(arg)) {
      filesize = arg.split('=')[1] ?? args[++i];
    } else if (/^-(?:m|A|B|C|g|t|T|-max-count|-glob|-type|-type-not|-context|-after-context|-before-context)$/.test(arg)) {
      i++;
    } else if (/^(?:--(?:files|files-with-matches|files-without-match|count|count-matches|quiet|silent)|-[nHiIvwFrREa]*[cqlL])$/.test(arg)
      && !(rg && arg.endsWith('L'))) {
      return false;
    }
  }
  // Allow a single literal file without probing the filesystem
  const single = paths.length === 1 && !/[*?[\]{}$]/.test(paths[0]) &&
    /(?:^|\/)(?:[^/]*\.[a-z\d_-]+|Makefile|Dockerfile|LICENSE|README)$/i.test(paths[0]);
  return !single && !(rg && boundedPreview(columns, filesize));
}

function risky(name, args) {
  const end = args.indexOf('--');
  const flags = end < 0 ? args : args.slice(0, end);
  if (flags.includes('--help') || flags.includes('--version')) return false;
  if (name === 'yes') return true;
  if (name === 'tail') return flags.some(a => /^(-[a-zA-Z]*[fF]|--follow(?:=|$))/.test(a));
  if (name === 'git' && args[0] === 'grep') return riskySearch(args.slice(1), false);
  const recursive = /^[efz]?grep$/.test(name) &&
    flags.some(a => /^(-[a-zA-Z]*[rR]|--(?:recursive|dereference-recursive|directories=recurse)$)/.test(a));
  return (name === 'rg' || recursive) && riskySearch(args, name === 'rg');
}

function capped(name, args) {
  if (name === 'wc') return true;
  if (name !== 'head') return false;
  const match = /^(?:-c ?|--bytes[= ])(\d+)$/.exec(args.join(' '));
  return !!match && Number(match[1]) <= 1024 * 1024;
}

function unbounded(line) {
  let pending = false;
  for (const { words, pipe, redirected } of stages(line)) {
    const [name, args] = command(words);
    pending = !redirected && ((pending && !capped(name, args)) || risky(name, args));
    if (pending && !pipe) return true;
  }
  return false;
}

let result = { decision: 'allow' };
try {
  const { hookEventName, toolCall } = JSON.parse(readFileSync(0, 'utf8'));
  const args = toolCall?.args;
  const line = args?.CommandLine ?? args?.commandLine ?? args?.command_line ?? args?.command;
  if (hookEventName === 'PreToolUse' && toolCall?.name === 'run_command' && typeof line === 'string' && unbounded(line)) {
    result = {
      decision: 'deny',
      reason: 'Anti-Power blocked potentially excessive output. Use counts, filenames, or quiet mode. For rg previews, try --max-columns 300 --max-filesize 2M -m 20. Preserve exit status and complete input for checks and edits.',
    };
  }
} catch {
  // Leave malformed input to the client
}
process.stdout.write(JSON.stringify(result));
