import { describe, expect, test } from 'bun:test';
import { projectLanguages } from '../web/atlas-languages.js';
import { kindMatches, NODE_LABELS } from '../web/atlas-core.js';
const file = path => ({ kind: 'file', source: { path } });
describe('Atlas 顶栏语言识别', () => {
  test('Java 源码和待解析文件准确计数，构建脚本及符号不重复计入', () => {
    const result = projectLanguages({ nodes: [
      file('app/src/main/java/demo/App.java'),
      { kind: 'file', pendingSource: { path: 'app/src/main/java/demo/Service.java' } },
      { kind: 'class', source: { path: 'app/src/main/java/demo/App.java' } },
      { kind: 'configuration', source: { path: 'build.gradle.kts' } },
      { kind: 'package', source: { path: 'pom.xml' } }
    ] });
    expect(result.caption).toBe('Java');
    expect(result.tooltip).toContain('Java：2 个（100.0%）');
    expect(result.tooltip).toContain('已载入 1 个 · 待解析 1 个');
    expect(result.tooltip).not.toContain('Kotlin');
  });
  test('JVM 专用声明有中文标签并能按类型和调用节点筛选', () => {
    for (const kind of ['record', 'annotation', 'object']) {
      expect(kindMatches({ kind }, 'type')).toBe(true);
      expect(NODE_LABELS[kind]).toBeDefined();
    }
    expect(kindMatches({ kind: 'constructor' }, 'function')).toBe(true);
    expect(kindMatches({ kind: 'field' }, 'field')).toBe(true);
    expect(kindMatches({ kind: 'property' }, 'field')).toBe(true);
    expect(NODE_LABELS.property).toBe('属性');
    expect(kindMatches({ kind: 'field' }, 'function')).toBe(false);
    expect(NODE_LABELS.constructor).toBe('构造器');
    expect(NODE_LABELS.field).toBe('字段');
  });
  test('Java、Kotlin 与 Groovy 混合项目只按实际源码文件计数', () => {
    const result = projectLanguages({ nodes: [
      file('src/main/java/App.java'), file('src/main/kotlin/Service.kt'), file('scripts/start.kts'),
      file('src/main/groovy/Worker.groovy'), file('scripts/a.gvy'), file('scripts/b.gy'), file('scripts/c.gsh'), file('scripts/release.gradle'), file('Jenkinsfile'),
      { kind: 'configuration', source: { path: 'settings.gradle.kts' } },
      { kind: 'package', source: { path: 'build.gradle.kts' } },
      { kind: 'object', source: { path: 'src/main/kotlin/Service.kt' } }
    ] });
    expect(result.tooltip).toContain('Java：1 个');
    expect(result.tooltip).toContain('Kotlin：2 个');
    expect(result.tooltip).toContain('Groovy：6 个');
    expect(result.tooltip).toContain('已载入 9 个 · 待解析 0 个');
  });
  test('新增六种语言覆盖声明文件、脚本、历史 PHP 后缀与 C++ 头文件', () => {
    const files = ['main.py', 'api.pyi', 'gui.pyw', 'main.go', 'main.php', 'view.phtml',
      'legacy.php3', 'legacy.php4', 'legacy.php5', 'legacy.php7', 'legacy.php8', 'App.cs', 'sample.csx',
      'main.c', 'api.h', 'Engine.C', 'lib.cc', 'main.cpp', 'sample.cxx', 'sample.c++', 'sample.cp',
      'api.hh', 'api.hpp', 'api.hxx', 'api.h++', 'Upper.H', 'inline.ipp', 'inline.inl', 'templates.tpp'];
    const result = projectLanguages({ nodes: files.map(file) });
    for (const [language, count] of [['Python', 3], ['Go', 1], ['PHP', 7], ['C#', 2], ['C', 2], ['C++', 14]]) {
      expect(result.tooltip).toContain(language + '：' + count + ' 个');
    }
    expect(result.tooltip).toContain('已载入 29 个 · 待解析 0 个');
  });
  test('C++ 的大写 C/H 后缀不因 Windows 路径去重而丢失', () => {
    const graph = { project: { root: 'C:/work/project' }, nodes: [
      { kind: 'file', pendingSource: { path: 'src/Engine.C' } },
      file('c:/work/project/src/Engine.C'), file('src/Api.H'), file('src/main.c')
    ] };
    const result = projectLanguages(graph);
    expect(result.tooltip).toContain('C++：2 个');
    expect(result.tooltip).toContain('C：1 个');
    expect(result.tooltip).toContain('已载入 3 个 · 待解析 0 个');
  });
  test('无数据不猜测', () => {
    expect(projectLanguages(null).caption).toBe('代码地图');
    expect(projectLanguages({ nodes: [{kind: 'module', name: 'rust'}] }).caption).toBe('代码地图');
  });
  test('统计真实源码文件，避免符号和重复路径放大数量', () => {
    const result = projectLanguages({ nodes: [file('backend/src/main.rs'), file('backend/src/lib.rs'), file('backend/src/lib.rs'),
      file('frontend/main.tsx'), {kind:'function', source:{path:'backend/src/main.rs'}}] });
    expect(result.caption).toBe('Rust · TypeScript');
    expect(result.tooltip).toContain('Rust：2 个（66.7%）');
    expect(result.tooltip).toContain('TypeScript：1 个（33.3%）');
  });
  test('同数量语言排序稳定；路径支持 Windows，长尾语言只在悬停展示', () => {
    const result = projectLanguages({ nodes: [file('src\\a.py'), file('src/b.rs'), file('src/c.go')] });
    expect(result.caption.split(' · ')).toHaveLength(2);
    expect(result.tooltip).toContain('Python：1 个');
    expect(result.tooltip).toContain('Go：1 个');
    expect(result.tooltip).toContain('Rust：1 个');
  });
  test('模块扩展名与 React 文件归入真实语言，不把 React 重复计数', () => {
    const result = projectLanguages({ nodes: [
      file('src/main.mts'), file('src/main.cts'), file('src/types.d.ts'), file('src/App.TSX'),
      file('src/index.mjs'), file('src/index.cjs'), file('src/Button.jsx'), file('src/utils.js'),
      file('package.json'), file('src/App.TSX')
    ] });
    expect(result.caption).toBe('JavaScript · TypeScript');
    expect(result.tooltip).toContain('JavaScript：4 个（50.0%）');
    expect(result.tooltip).toContain('TypeScript：4 个（50.0%）');
    expect(result.tooltip).not.toContain('React：');
  });
  test('Vue 与模板、样式语言按真实文件统计，同文件的嵌入脚本不重复计数', () => {
    const result = projectLanguages({ nodes: [
      file('src/App.vue'), file('index.html'), file('legacy.HTM'), file('style.css'),
      file('theme.scss'), file('theme.sass'), file('theme.less'), file('theme.styl'), file('theme.stylus'),
      { kind: 'component', source: { path: 'src/App.vue' } },
      { kind: 'function', source: { path: 'src/App.vue' } },
      { kind: 'selector', source: { path: 'style.css' } }
    ] });
    for (const language of ['Vue', 'CSS', 'Less']) expect(result.tooltip).toContain(language + '：1 个（11.1%）');
    for (const language of ['HTML', 'Sass', 'Stylus']) expect(result.tooltip).toContain(language + '：2 个（22.2%）');
  });
});


describe('Atlas 当前范围与待解析源码语言', () => {
  const catalog = () => ({
    project: { root: '/work/project', language: 'mixed' },
    nodes: [
      { id: 'root', kind: 'project', name: 'project' },
      { id: 'src', kind: 'directory', name: 'src', qualifiedName: 'src', parentId: 'root',
        pendingSource: { path: 'src', kind: 'directory' } },
      { id: 'rust', kind: 'file', name: 'lib.rs', parentId: 'src',
        pendingSource: { path: 'src/lib.rs', kind: 'file' } },
      { id: 'web', kind: 'directory', name: 'web', qualifiedName: 'web', parentId: 'root' },
      { id: 'js', kind: 'file', parentId: 'web', source: { path: 'web/main.js' } },
      { id: 'sibling', kind: 'file', source: { path: 'src-old/legacy.py' } },
      { id: 'external', kind: 'file', external: true, source: { path: 'vendor/other.cpp' } }
    ],
    edges: [{ kind: 'calls', from: 'js', to: 'rust' }]
  });
  test('待解析文件按扩展名识别，同时明确尚未解析', () => {
    const result = projectLanguages({ nodes: [catalog().nodes[2]] });
    expect(result.caption).toBe('Rust');
    expect(result.tooltip).toContain('已载入 0 个 · 待解析 1 个');
    expect(result.tooltip).not.toContain('已分析源码文件');
  });
  test('聚焦目录只统计其路径范围，目录完成本层后仍保持范围', () => {
    const graph = catalog();
    for (const pending of [true, false]) {
      if (!pending) delete graph.nodes[1].pendingSource;
      const result = projectLanguages(graph, { focusedNode: 'src' });
      expect(result.caption).toBe('Rust');
      expect(result.tooltip).toContain('当前目录：src');
      expect(result.tooltip).not.toContain('JavaScript：');
      expect(result.tooltip).not.toContain('Python：');
    }
  });
  test('目录分析范围优先于邻居节点，不把上游语言混入中心范围', () => {
    const result = projectLanguages(catalog(), { focusedNode: 'js',
      analysisScope: { kind: 'directory', path: 'src', label: 'src' } });
    expect(result.caption).toBe('Rust');
    expect(result.tooltip).toContain('已载入 0 个 · 待解析 1 个');
  });
  test('文件及其符号聚焦使用本文件语言，返回项目恢复已发现语言', () => {
    const graph = catalog();
    graph.nodes.push({ id: 'symbol', kind: 'function', parentId: 'js',
      source: { path: 'web/main.js' } });
    for (const focusedNode of ['js', 'symbol']) {
      expect(projectLanguages(graph, { focusedNode }).caption).toBe('JavaScript');
    }
    const result = projectLanguages(graph, { focusedNode: 'root' });
    for (const language of ['Rust', 'JavaScript', 'Python']) expect(result.tooltip).toContain(language + '：1 个');
    expect(result.tooltip).not.toContain('C++');
  });
  test('Rust 文件聚焦不把 mod 后代的其它源码文件计入本文件', () => {
    const graph = { nodes: [
      { id: 'lib', kind: 'file', source: { path: 'src/lib.rs' } },
      { id: 'mod', kind: 'module', parentId: 'lib', source: { path: 'src/lib.rs' } },
      { id: 'child', kind: 'file', parentId: 'mod', source: { path: 'src/child.rs' } }
    ] };
    const result = projectLanguages(graph, { focusedNode: 'lib' });
    expect(result.tooltip).toContain('Rust：1 个（100.0%）');
    expect(result.tooltip).toContain('已载入 1 个 · 待解析 0 个');
  });
  test('同一 Windows 文件的绝对和相对路径合并，解析状态与顺序无关', () => {
    const nodes = [
      { kind: 'file', pendingSource: { path: 'src\\lib.RS' } },
      file('c:\\Work\\Project\\SRC\\lib.rs'),
      file('C:/work/project/src/./lib.rs')
    ];
    for (const ordered of [nodes, [...nodes].reverse()]) {
      const result = projectLanguages({ project: { root: 'C:/Work/Project' }, nodes: ordered });
      expect(result.tooltip).toContain('Rust：1 个（100.0%）');
      expect(result.tooltip).toContain('已载入 1 个 · 待解析 0 个');
    }
  });
  test('明确的空范围不回退全图；包范围也包含待解析源码', () => {
    const graph = catalog();
    const empty = projectLanguages(graph, { analysisScope: { kind: 'directory', path: 'missing', label: 'missing' } });
    expect(empty.caption).toBe('代码地图');
    expect(empty.tooltip).not.toContain('JavaScript');
    const pkg = projectLanguages(graph, { analysisScope: { kind: 'package', path: 'src', label: 'core' } });
    expect(pkg.caption).toBe('Rust');
    expect(pkg.tooltip).toContain('当前包：core');
    const root = projectLanguages(graph, { analysisScope: { kind: 'package', path: '', label: 'project' } });
    expect(root.tooltip).toContain('Rust：1 个');
    expect(root.tooltip).toContain('JavaScript：1 个');
  });
  test('Unix 区分大小写文件，扩展名不区分大小写', () => {
    const result = projectLanguages({ project: { root: '/work/project' },
      nodes: [file('src/Utils.rs'), file('src/utils.RS')] });
    expect(result.tooltip).toContain('Rust：2 个（100.0%）');
  });
});


describe('新增语言与声明类型展示', () => {
  test('扩展九种语言按源码计数，脚本构建清单不充当源码', () => {
    const result = projectLanguages({ nodes: [
      ...['main.dart', 'Main.swift', 'worker.ex', 'script.exs', 'Main.hs', 'Notes.lhs', 'Main.scala', 'sample.sc',
        'main.rb', 'task.rake', 'sample.gemspec', 'Rakefile', 'main.odin', 'main.zig', 'View.m', 'Bridge.mm'].map(file),
      file('Package.swift'), file('mix.exs'), file('build.zig'),
      { kind: 'configuration', source: { path: 'pubspec.yaml' } },
      { kind: 'configuration', source: { path: 'Gemfile' } },
      { kind: 'configuration', source: { path: 'build.sbt' } }
    ] });
    for (const [language, count] of [['Dart', 1], ['Swift', 1], ['Elixir', 2], ['Haskell', 2], ['Scala', 2], ['Ruby', 4], ['Odin', 1], ['Zig', 1], ['Objective-C', 1], ['Objective-C++', 1]]) {
      expect(result.tooltip).toContain(language + '：' + count + ' 个');
    }
    expect(result.tooltip).toContain('已载入 16 个 · 待解析 0 个');
  });
  test('混入、扩展和类型别名使用中文标签与类型筛选', () => {
    for (const [kind, text] of [['mixin', '混入'], ['extension', '扩展'], ['type-alias', '类型别名']]) {
      expect(NODE_LABELS[kind]).toBe(text);
      expect(kindMatches({ kind }, 'type')).toBe(true);
      expect(kindMatches({ kind }, 'function')).toBe(false);
    }
  });
});
