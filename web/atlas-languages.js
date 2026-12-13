// 仅统计分析图中实际存在的源码文件，不用包名或节点数推测语言。
const extensions = new Map(Object.entries({
  rs: 'Rust', java: 'Java', kt: 'Kotlin', kts: 'Kotlin', ts: 'TypeScript', tsx: 'TypeScript', mts: 'TypeScript', cts: 'TypeScript',
  js: 'JavaScript', jsx: 'JavaScript', mjs: 'JavaScript', cjs: 'JavaScript', py: 'Python', go: 'Go', c: 'C', h: 'C',
  cc: 'C++', cpp: 'C++', cxx: 'C++', hpp: 'C++', cs: 'C#', swift: 'Swift',
  rb: 'Ruby', php: 'PHP', dart: 'Dart', vue: 'Vue', svelte: 'Svelte',
  html: 'HTML', htm: 'HTML', css: 'CSS', scss: 'Sass', sass: 'Sass', less: 'Less',
  styl: 'Stylus', stylus: 'Stylus', sql: 'SQL', sh: 'Shell', lua: 'Lua'
}));
export function projectLanguages(graph) {
  const seen = new Set(), counts = new Map();
  for (const node of graph?.nodes || []) {
    if (node.kind !== 'file' || !node.source?.path) continue;
    const path = String(node.source.path).replace(/\\/g, '/').toLowerCase();
    if (seen.has(path)) continue;
    seen.add(path);
    const ext = path.split('/').pop().split('.').pop();
    const language = extensions.get(ext);
    if (language) counts.set(language, (counts.get(language) || 0) + 1);
  }
  const ranked = [...counts].sort((a, b) => b[1] - a[1] || a[0].localeCompare(b[0]));
  const total = ranked.reduce((sum, [, count]) => sum + count, 0);
  return {
    caption: ranked.length ? ranked.slice(0, 2).map(([language]) => language).join(' · ') : '代码地图',
    tooltip: ranked.length ? '已分析源码文件（不代表全项目）：\n' + ranked.map(([language, count]) => `${language}：${count} 个（${(count / total * 100).toFixed(1)}%）`).join('\n') : '尚无可识别的源码语言，分析项目后更新'
  };
}
