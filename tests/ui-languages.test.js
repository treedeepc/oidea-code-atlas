import { describe, expect, test } from 'bun:test';
import { projectLanguages } from '../web/atlas-languages.js';
const file = path => ({ kind: 'file', source: { path } });
describe('Atlas 顶栏语言识别', () => {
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
