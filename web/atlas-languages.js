import { descendants, indexGraph } from './atlas-core.js';

// 语言由已发现的文件路径识别；目录清单与已载入源码分开计数，不推断解析成功。
const extensions = new Map(Object.entries({
  md: 'Markdown', markdown: 'Markdown', rs: 'Rust', java: 'Java', kt: 'Kotlin', kts: 'Kotlin', groovy: 'Groovy', gvy: 'Groovy', gy: 'Groovy', gsh: 'Groovy', gradle: 'Groovy', ts: 'TypeScript', tsx: 'TypeScript', mts: 'TypeScript', cts: 'TypeScript',
  js: 'JavaScript', jsx: 'JavaScript', mjs: 'JavaScript', cjs: 'JavaScript', py: 'Python', pyi: 'Python', pyw: 'Python', go: 'Go', c: 'C', h: 'C',
  cc: 'C++', cpp: 'C++', cxx: 'C++', 'c++': 'C++', cp: 'C++', hh: 'C++', hpp: 'C++', hxx: 'C++',
  'h++': 'C++', ipp: 'C++', inl: 'C++', tpp: 'C++', cs: 'C#', csx: 'C#', swift: 'Swift',
  rb: 'Ruby', php: 'PHP', phtml: 'PHP', php3: 'PHP', php4: 'PHP', php5: 'PHP', php7: 'PHP', php8: 'PHP',
  dart: 'Dart', ex: 'Elixir', exs: 'Elixir', hs: 'Haskell', lhs: 'Haskell', scala: 'Scala', sc: 'Scala',
  rake: 'Ruby', gemspec: 'Ruby', odin: 'Odin', zig: 'Zig', m: 'Objective-C', mm: 'Objective-C++',
  vue: 'Vue', svelte: 'Svelte',
  html: 'HTML', htm: 'HTML', css: 'CSS', scss: 'Sass', sass: 'Sass', less: 'Less',
  styl: 'Stylus', stylus: 'Stylus', sql: 'SQL', sh: 'Shell', lua: 'Lua'
}));

const sourcePath = node => node?.source?.path || node?.pendingSource?.path || '';
const absolutePath = path => /^(?:\/|[A-Za-z]:\/)/.test(path);
const windowsPath = path => /^(?:[A-Za-z]:[\\/]|\\\\|\/\/)/.test(String(path || ''));
function cleanPath(value) {
  return String(value || '').replaceAll('\\', '/').split('/').filter(part => part !== '.')
    .join('/').replace(/\/+/g, '/').replace(/(.)\/$/, '$1');
}
function fileKey(value, root) {
  let path = cleanPath(value);
  if (!path) return '';
  const base = cleanPath(root);
  if (!absolutePath(path) && base) path = cleanPath(base + '/' + path);
  return windowsPath(root) || windowsPath(value) ? path.toLowerCase() : path;
}
function languageScope(graph, options) {
  const root = graph?.project?.root || '';
  const pathOf = node => fileKey(sourcePath(node), root);
  const within = prefix => node => !node.external && Boolean(prefix) && pathOf(node).startsWith(prefix.replace(/\/$/, '') + '/');
  const scope = options.analysisScope;
  if (scope) {
    const valid = ['directory', 'package'].includes(scope.kind) && typeof scope.path === 'string' &&
      !absolutePath(cleanPath(scope.path)) && !scope.path.replaceAll('\\', '/').split('/').includes('..');
    return { label: (scope.kind === 'package' ? '当前包' : '当前目录') + '：' + (scope.label || scope.path || '项目根目录'),
      includes: valid ? within(cleanPath(scope.path) ? fileKey(scope.path, root) : fileKey(root, '')) : () => false };
  }
  const index = options.index || (options.focusedNode ? indexGraph(graph) : null);
  const focused = index?.nodes.get(options.focusedNode);
  if (!focused || focused.kind === 'project') return { label: '项目已发现源码', includes: node => !node.external };
  if (focused.kind === 'directory') {
    // 本层清单完成后 pendingSource 会被清除，qualifiedName 仍保留真实相对目录。
    const path = sourcePath(focused) || focused.qualifiedName;
    return { label: '当前目录：' + (path || focused.name || '目录'), includes: within(fileKey(path, root)) };
  }
  const ownPath = pathOf(focused);
  if (focused.kind === 'file') return {
    label: '当前文件：' + (focused.name || sourcePath(focused)),
    includes: node => Boolean(node.external) === Boolean(focused.external) && Boolean(ownPath) && pathOf(node) === ownPath
  };
  const ids = descendants(focused.id, index);
  return { label: (focused.kind === 'package' ? '当前包' : '当前范围') + '：' + (focused.name || sourcePath(focused) || focused.id),
    includes: node => Boolean(node.external) === Boolean(focused.external) &&
      (ids.has(node.id) || Boolean(ownPath) && pathOf(node) === ownPath) };
}
export function projectLanguages(graph, options = {}) {
  const files = new Map(), counts = new Map(), scope = languageScope(graph, options);
  for (const node of graph?.nodes || []) {
    if (node.kind !== 'file' || !sourcePath(node) || !scope.includes(node)) continue;
    const path = fileKey(sourcePath(node), graph?.project?.root);
    // .C / .H denote C++ even when the Windows path identity is case-folded.
    const original = cleanPath(sourcePath(node)).split('/').pop();
    const suffix = original.split('.').pop();
    const filename = original.toLowerCase();
    if (['package.swift', 'mix.exs', 'build.zig'].includes(filename)) continue;
    const language = ['C', 'H'].includes(suffix) ? 'C++' :
      filename === 'jenkinsfile' ? 'Groovy' : filename === 'rakefile' ? 'Ruby' : extensions.get(filename.split('.').pop());
    if (!language) continue;
    const previous = files.get(path);
    files.set(path, { language: previous?.loaded && !node.source?.path ? previous.language : language,
      loaded: Boolean(node.source?.path) || Boolean(previous?.loaded) });
  }
  let loaded = 0;
  for (const file of files.values()) {
    counts.set(file.language, (counts.get(file.language) || 0) + 1);
    if (file.loaded) loaded++;
  }
  const ranked = [...counts].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
  const total = files.size;
  return {
    caption: ranked.length ? ranked.slice(0, 2).map(([language]) => language).join(' · ') : '代码地图',
    tooltip: ranked.length ? scope.label + '\n按文件扩展名识别已发现源码，不代表完整项目或分析已完成。\n已载入 ' + loaded + ' 个 · 待解析 ' + (total - loaded) + ' 个\n' +
      ranked.map(([language, count]) => language + '：' + count + ' 个（' + (count / total * 100).toFixed(1) + '%）').join('\n') :
      scope.label + '\n尚无可识别的源码语言，发现源码文件后更新'
  };
}
