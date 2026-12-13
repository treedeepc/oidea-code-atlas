import { describe, expect, test } from 'bun:test';

const manifest = Bun.TOML.parse(await Bun.file(new URL('../plugin.toml', import.meta.url)).text());
const menus = manifest.contributes.menus;
const commands = new Map(manifest.contributes.commands.map(command => [command.id, command]));

describe('Atlas 原生菜单贡献', () => {
  test('宿主投影不会因 menu/command 重复而覆盖范围入口', () => {
    // OpenIDEA 0.1.59 的菜单贡献 key 是 menu/command；投影 Map 在求值 when 前按 key 去重。
    // 不同 when 并不能让同一菜单中的重复 command 共存。
    const projected = new Map(menus.map(menu => [`${menu.menu}/${menu.command}`, menu]));
    expect(projected.size).toBe(menus.length);
    for (const menu of menus) {
      expect(commands.has(menu.command)).toBe(true);
      expect(Buffer.byteLength(menu.when ?? '', 'utf8')).toBeLessThanOrEqual(512);
    }
  });

  test('项目树与标签页分别保留范围命令和全部源码扩展名', () => {
    const extensions = [
      '.rs', '.ts', '.tsx', '.mts', '.cts', '.js', '.jsx', '.mjs', '.cjs',
      '.vue', '.html', '.htm', '.css', '.scss', '.sass', '.less', '.styl', '.stylus'
    ];
    for (const location of ['projectView.context', 'editorTab.context']) {
      const entries = menus.filter(menu => menu.menu === location);
      expect(entries).toHaveLength(2);
      const scope = entries.find(menu => menu.command === 'analyze-current');
      const source = entries.find(menu => menu.command === 'analyze-file');
      expect(scope).toBeDefined();
      expect(source).toBeDefined();
      expect(scope.when).toContain('resourceSelectionCount==1');
      expect(scope.when).toContain('resourceFilename==Cargo.toml');
      expect(scope.when).toContain('resourceFilename==package.json');
      expect(source.when).toContain('resourceSelectionCount==1&&!resourceIsDir');
      const sourceExtensions = [...source.when.matchAll(/resourceExtname==([^)|&]+)/g)].map(match => match[1]);
      expect(sourceExtensions).toEqual(extensions);
      expect(commands.get(source.command).title).toBe(commands.get(scope.command).title);
    }
    expect(menus.find(menu => menu.menu === 'projectView.context' && menu.command === 'analyze-current').when)
      .toContain('(resourceIsDir||');
    expect(menus.find(menu => menu.menu === 'editorTab.context' && menu.command === 'analyze-current').when)
      .toContain('&&!resourceIsDir&&');
  });
});
