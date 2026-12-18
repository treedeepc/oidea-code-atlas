import { describe, expect, test } from 'bun:test';

const manifest = Bun.TOML.parse(await Bun.file(new URL('../plugin.toml', import.meta.url)).text());
const menus = manifest.contributes.menus;
const commands = new Map(manifest.contributes.commands.map(command => [command.id, command]));

describe('Atlas 原生菜单贡献', () => {
  test('编辑器正文提供三种 JVM 语言入口', () => {
    const editor = menus.find(menu => menu.menu === 'editor.context');
    for (const language of ['java', 'kotlin', 'groovy']) expect(editor.when).toContain('editorLangId==' + language);
  });
  test('新增语言在正文、项目树和标签页中具有完整入口', () => {
    const editor = menus.filter(menu => menu.menu === 'editor.context').map(menu => menu.when).join('||');
    for (const language of ['markdown', 'python', 'go', 'php', 'csharp', 'c', 'cpp', 'dart', 'swift', 'elixir', 'haskell', 'scala', 'ruby', 'odin', 'zig', 'objc', 'objective-c', 'objective-cpp']) {
      expect(editor).toContain('editorLangId==' + language);
    }
    const polyglot = ['.py', '.pyi', '.pyw', '.go', '.php', '.phtml', '.php3', '.php4', '.php5', '.php7', '.php8', '.cs', '.csx', '.md', '.MD', '.markdown', '.MARKDOWN'];
    const native = ['.c', '.h', '.C', '.cc', '.cpp', '.cxx', '.c++', '.cp', '.hh', '.hpp', '.hxx', '.h++', '.H', '.inl', '.ipp', '.tpp', '.m', '.mm'];
    const manifests = ['pyproject.toml', 'setup.cfg', 'requirements.txt', 'Pipfile',
      'go.mod', 'composer.json', 'CMakeLists.txt', 'meson.build', 'Makefile', 'makefile', 'vcpkg.json', 'conanfile.txt', 'Podfile', 'project.pbxproj',
      'pubspec.yaml', 'Package.swift', 'mix.exs', 'cabal.project', 'stack.yaml', 'build.sbt', 'Gemfile', 'build.zig.zon', 'build.zig', 'ols.json'];
    for (const location of ['projectView.context', 'editorTab.context']) {
      const entries = menus.filter(menu => menu.menu === location);
      const source = entries.find(menu => menu.command === 'analyze-polyglot-file');
      const cpp = entries.find(menu => menu.command === 'analyze-native-file');
      const extensions = entry => [...entry.when.matchAll(/resourceExtname==([^)|&]+)/g)].map(match => match[1].replace(/^['"]|['"]$/g, ''));
      expect(extensions(source)).toEqual(polyglot);
      expect(extensions(cpp)).toEqual(native);
      const packages = entries.filter(menu => ['analyze-python-package', 'analyze-polyglot-package', 'analyze-native-package', 'analyze-extra-package'].includes(menu.command));
      const conditions = packages.map(menu => menu.when).join('||');
      for (const manifest of manifests) expect(conditions).toContain('resourceFilename==' + manifest);
      for (const suffix of ['.csproj', '.vcxproj', '.cabal', '.podspec']) expect(conditions).toContain('resourceExtname==' + suffix);
      for (const entry of [source, cpp, ...packages]) {
        expect(entry.when).toContain('resourceSelectionCount==1&&!resourceIsDir');
        expect(commands.get(entry.command).hidden).toBe(true);
        expect(commands.get(entry.command).title).toBe('Atlas: Analyze Current');
      }
    }
  });
  test('宿主投影不会因 menu/command 重复而覆盖范围入口', () => {
    // OpenIDEA 0.1.59 的菜单贡献 key 是 menu/command；投影 Map 在求值 when 前按 key 去重。
    // 不同 when 并不能让同一菜单中的重复 command 共存。
    const projected = new Map(menus.map(menu => [`${menu.menu}/${menu.command}`, menu]));
    expect(projected.size).toBe(menus.length);
    for (const menu of menus) {
      expect(commands.has(menu.command)).toBe(true);
      expect(Buffer.byteLength(menu.when ?? '', 'utf8')).toBeLessThanOrEqual(512);
      // The host permits '+' only inside a quoted comparison value.
      expect((menu.when ?? '').replace(/'[^']*'|"[^"]*"/g, 'literal')).not.toMatch(/[^A-Za-z0-9_.:/()=!&|\s-]/);
    }
  });

  test('项目树文档单选只显示一个阅读入口，目录和源码不占用此入口', async () => {
    const entries = menus.filter(m => m.command.startsWith("read-document"));
    const locale = JSON.parse(await Bun.file(new URL("../locales/zh-CN.json", import.meta.url)).text());
    for (const entry of entries) {
      expect(entry.menu).toBe("projectView.context");
      expect(entry.when).toStartWith("resourceSelectionCount==1&&!resourceIsDir&&");
      expect(commands.get(entry.command).hidden).toBe(true);
      expect(locale[commands.get(entry.command).title]).toBe("Atlas：阅读");
    }
    const matches = ext => entries.filter(m => m.when.split(/[()|]/).includes("resourceExtname==."+ext));
    for (const ext of ["txt","TXT","md","json","csv","docx","pdf","xlsx","pptx","epub","rtf"]) expect(matches(ext)).toHaveLength(1);
    for (const ext of ["rs","png","zip","exe"]) expect(matches(ext)).toHaveLength(0);
  });
  test('项目树与标签页分别保留范围命令和全部源码扩展名', () => {
    const extensions = [
      '.rs', '.ts', '.tsx', '.mts', '.cts', '.js', '.jsx', '.mjs', '.cjs',
      '.vue', '.html', '.htm', '.css', '.scss', '.sass', '.less', '.styl', '.stylus'
    ];
    for (const location of ['projectView.context', 'editorTab.context']) {
      const entries = menus.filter(menu => menu.menu === location && menu.command.startsWith('analyze-'));
      expect(entries).toHaveLength(10);
      const scope = entries.find(menu => menu.command === 'analyze-current');
      const source = entries.find(menu => menu.command === 'analyze-file');
      const jvm = entries.find(menu => menu.command === 'analyze-jvm-file');
      expect(scope).toBeDefined();
      expect(source).toBeDefined();
      expect(jvm).toBeDefined();
      expect([...jvm.when.matchAll(/resourceExtname==([^)|&]+)/g)].map(match => match[1].replace(/^['"]|['"]$/g, '')))
        .toEqual(['.java', '.kt', '.kts', '.groovy', '.gvy', '.gy', '.gsh', '.gradle']);
      expect(jvm.when).toContain('resourceSelectionCount==1&&!resourceIsDir');
      expect(jvm.when).toContain('resourceFilename!=build.gradle.kts');
      expect(jvm.when).toContain('resourceFilename!=settings.gradle.kts');
      expect(jvm.when).toContain('resourceFilename!=build.gradle');
      expect(jvm.when).toContain('resourceFilename!=settings.gradle');
      expect(jvm.when).toContain('resourceFilename==Jenkinsfile');
      expect(commands.get(jvm.command).title).toBe(commands.get(scope.command).title);
      expect(scope.when).toContain('resourceSelectionCount==1');
      expect(scope.when).toContain('resourceFilename==Cargo.toml');
      expect(scope.when).toContain('resourceFilename==package.json');
      for (const name of ['pom.xml', 'build.gradle', 'build.gradle.kts', 'settings.gradle', 'settings.gradle.kts']) {
        expect(scope.when).toContain('resourceFilename==' + name);
      }
      expect(source.when).toContain('resourceSelectionCount==1&&!resourceIsDir');
      const sourceExtensions = [...source.when.matchAll(/resourceExtname==([^)|&]+)/g)].map(match => match[1].replace(/^['"]|['"]$/g, ''));
      expect(sourceExtensions).toEqual(extensions);
      expect(commands.get(source.command).title).toBe(commands.get(scope.command).title);
    }
    expect(menus.find(menu => menu.menu === 'projectView.context' && menu.command === 'analyze-current').when)
      .toContain('(resourceIsDir||');
    expect(menus.find(menu => menu.menu === 'editorTab.context' && menu.command === 'analyze-current').when)
      .toContain('&&!resourceIsDir&&');
  });
});


describe('新增源码与市场推荐范围同步', () => {
  test('扩展源码菜单覆盖全部后缀并将脚本清单留给包入口', () => {
    for (const location of ['projectView.context', 'editorTab.context']) {
      const entry = menus.find(menu => menu.menu === location && menu.command === 'analyze-extra-file');
      const extensions = [...entry.when.matchAll(/resourceExtname==([^)|&]+)/g)].map(match => match[1].replace(/^['"]|['"]$/g, ''));
      expect(extensions).toEqual(['.dart', '.swift', '.ex', '.exs', '.hs', '.lhs', '.scala', '.sc', '.rb', '.rake', '.gemspec', '.odin', '.zig']);
      expect(entry.when).toContain('resourceFilename==Rakefile');
      for (const name of ['Package.swift', 'mix.exs', 'build.zig']) expect(entry.when).toContain('resourceFilename!=' + name);
      expect(commands.get(entry.command).hidden).toBe(true);
    }
  });
  test('推荐记录保留旧宿主前八项并覆盖实际源码与包清单', async () => {
    const metadata = Bun.TOML.parse(await Bun.file(new URL('../marketplace/treedeep.atlas.toml', import.meta.url)).text());
    const language = await Bun.file(new URL('../src/language.rs', import.meta.url)).text();
    const names = key => [...language.match(new RegExp('pub const ' + key + '[^=]*= &\\[([\\s\\S]*?)\\];'))[1].matchAll(/"([^"]+)"/g)].map(match => match[1].replace(/^['"]|['"]$/g, ''));
    const suggestions = metadata.suggest;
    expect(suggestions.slice(0, 8)).toEqual(['Cargo.toml', 'Cargo.lock', 'package.json', 'tsconfig.json', 'jsconfig.json', 'index.html', 'style.css', 'styles.css']);
    expect(suggestions.length).toBeLessThanOrEqual(128);
    expect(new Set(suggestions).size).toBe(suggestions.length);
    for (const glob of names('SOURCE_GLOBS')) expect(suggestions).toContain(glob.startsWith('**/*.') ? glob : glob.slice(3));
    for (const path of names('PACKAGE_MANIFEST_NAMES')) expect(suggestions).toContain(path);
    for (const glob of names('NAMED_MANIFEST_GLOBS')) expect(suggestions).toContain(glob);
    for (const suggestion of suggestions) {
      expect(suggestion.length).toBeLessThanOrEqual(128);
      if (suggestion.includes('*')) expect(suggestion).toMatch(/^\*\*\/\*\.[A-Za-z0-9][A-Za-z0-9_+-]{0,31}$/);
      else expect(suggestion).not.toMatch(/(?:^\/|\\|:|\0|\?|\.\.)/);
    }
    expect(manifest.suggest).toBeUndefined();
    expect(manifest.recommendations).toBeUndefined();
    expect(manifest.activation).toEqual(['on-view:atlas']);
  });
});
