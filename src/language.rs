//! Shared source admission for discovery, analysis, and incremental cache invalidation.
//! React is expressed by JSX/TSX syntax; it is not a separate source language.
pub const SOURCE_GLOBS: &[&str] = &[
    "**/*.md",
    "**/*.MD",
    "**/*.markdown",
    "**/*.MARKDOWN",
    "**/*.rs",
    "**/*.java",
    "**/*.kt",
    "**/*.kts",
    "**/*.groovy",
    "**/*.gvy",
    "**/*.gy",
    "**/*.gsh",
    "**/*.gradle",
    "**/Jenkinsfile",
    "**/*.ts",
    "**/*.tsx",
    "**/*.js",
    "**/*.jsx",
    "**/*.mts",
    "**/*.cts",
    "**/*.mjs",
    "**/*.cjs",
    "**/*.vue",
    "**/*.html",
    "**/*.htm",
    "**/*.css",
    "**/*.scss",
    "**/*.sass",
    "**/*.less",
    "**/*.styl",
    "**/*.stylus",
    "**/*.py",
    "**/*.pyi",
    "**/*.pyw",
    "**/*.go",
    "**/*.php",
    "**/*.phtml",
    "**/*.php3",
    "**/*.php4",
    "**/*.php5",
    "**/*.php7",
    "**/*.php8",
    "**/*.cs",
    "**/*.csx",
    "**/*.c",
    "**/*.h",
    "**/*.C",
    "**/*.cc",
    "**/*.cpp",
    "**/*.cxx",
    "**/*.c++",
    "**/*.cp",
    "**/*.hh",
    "**/*.hpp",
    "**/*.hxx",
    "**/*.h++",
    "**/*.H",
    "**/*.inl",
    "**/*.ipp",
    "**/*.tpp",
    "**/*.dart",
    "**/*.swift",
    "**/*.ex",
    "**/*.exs",
    "**/*.hs",
    "**/*.lhs",
    "**/*.scala",
    "**/*.sc",
    "**/*.rb",
    "**/*.rake",
    "**/*.gemspec",
    "**/*.odin",
    "**/*.zig",
    "**/*.m",
    "**/*.mm",
    "**/Rakefile",
];

pub const MANIFEST_NAMES: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
    "package.json",
    "tsconfig.json",
    "jsconfig.json",
    "pyproject.toml",
    "setup.cfg",
    "requirements.txt",
    "Pipfile",
    "Pipfile.lock",
    "poetry.lock",
    "uv.lock",
    "go.mod",
    "go.sum",
    "go.work",
    "go.work.sum",
    "composer.json",
    "composer.lock",
    "Directory.Build.props",
    "Directory.Build.targets",
    "Directory.Packages.props",
    "packages.config",
    "packages.lock.json",
    "global.json",
    "CMakeLists.txt",
    "CMakePresets.json",
    "compile_commands.json",
    "meson.build",
    "meson_options.txt",
    "Makefile",
    "makefile",
    "vcpkg.json",
    "conanfile.txt",
    "pubspec.yaml",
    "pubspec.lock",
    "Package.swift",
    "Package.resolved",
    "mix.exs",
    "mix.lock",
    "cabal.project",
    "cabal.project.freeze",
    "stack.yaml",
    "stack.yaml.lock",
    "build.sbt",
    "Gemfile",
    "Gemfile.lock",
    "build.zig",
    "build.zig.zon",
    "ols.json",
    "Podfile",
    "Podfile.lock",
    "Cartfile",
    "project.pbxproj",
];

pub const ANALYSIS_GLOBS: &[&str] = &[
    "**/*.md",
    "**/*.MD",
    "**/*.markdown",
    "**/*.MARKDOWN",
    "**/*.rs",
    "**/*.java",
    "**/*.kt",
    "**/*.kts",
    "**/*.groovy",
    "**/*.gvy",
    "**/*.gy",
    "**/*.gsh",
    "**/*.gradle",
    "**/Jenkinsfile",
    "**/*.ts",
    "**/*.tsx",
    "**/*.js",
    "**/*.jsx",
    "**/*.mts",
    "**/*.cts",
    "**/*.mjs",
    "**/*.cjs",
    "**/*.vue",
    "**/*.html",
    "**/*.htm",
    "**/*.css",
    "**/*.scss",
    "**/*.sass",
    "**/*.less",
    "**/*.styl",
    "**/*.stylus",
    "**/Cargo.toml",
    "**/Cargo.lock",
    "**/pom.xml",
    "**/build.gradle",
    "**/build.gradle.kts",
    "**/settings.gradle",
    "**/settings.gradle.kts",
    "**/package.json",
    "**/tsconfig.json",
    "**/jsconfig.json",
    "**/*.py",
    "**/*.pyi",
    "**/*.pyw",
    "**/*.go",
    "**/*.php",
    "**/*.phtml",
    "**/*.php3",
    "**/*.php4",
    "**/*.php5",
    "**/*.php7",
    "**/*.php8",
    "**/*.cs",
    "**/*.csx",
    "**/*.c",
    "**/*.h",
    "**/*.C",
    "**/*.cc",
    "**/*.cpp",
    "**/*.cxx",
    "**/*.c++",
    "**/*.cp",
    "**/*.hh",
    "**/*.hpp",
    "**/*.hxx",
    "**/*.h++",
    "**/*.H",
    "**/*.inl",
    "**/*.ipp",
    "**/*.tpp",
    "**/pyproject.toml",
    "**/setup.cfg",
    "**/requirements.txt",
    "**/Pipfile",
    "**/Pipfile.lock",
    "**/poetry.lock",
    "**/uv.lock",
    "**/go.mod",
    "**/go.sum",
    "**/go.work",
    "**/go.work.sum",
    "**/composer.json",
    "**/composer.lock",
    "**/Directory.Build.props",
    "**/Directory.Build.targets",
    "**/Directory.Packages.props",
    "**/packages.config",
    "**/packages.lock.json",
    "**/global.json",
    "**/CMakeLists.txt",
    "**/CMakePresets.json",
    "**/compile_commands.json",
    "**/meson.build",
    "**/meson_options.txt",
    "**/Makefile",
    "**/makefile",
    "**/vcpkg.json",
    "**/conanfile.txt",
    "**/*.csproj",
    "**/*.sln",
    "**/*.slnx",
    "**/*.vcxproj",
    "**/*.dart",
    "**/*.swift",
    "**/*.ex",
    "**/*.exs",
    "**/*.hs",
    "**/*.lhs",
    "**/*.scala",
    "**/*.sc",
    "**/*.rb",
    "**/*.rake",
    "**/*.gemspec",
    "**/*.odin",
    "**/*.zig",
    "**/*.m",
    "**/*.mm",
    "**/Rakefile",
    "**/pubspec.yaml",
    "**/pubspec.lock",
    "**/Package.swift",
    "**/Package.resolved",
    "**/mix.exs",
    "**/mix.lock",
    "**/cabal.project",
    "**/cabal.project.freeze",
    "**/stack.yaml",
    "**/stack.yaml.lock",
    "**/build.sbt",
    "**/Gemfile",
    "**/Gemfile.lock",
    "**/build.zig",
    "**/build.zig.zon",
    "**/ols.json",
    "**/Podfile",
    "**/Podfile.lock",
    "**/Cartfile",
    "**/project.pbxproj",
    "**/*.cabal",
    "**/*.podspec",
];

pub const CONTEXT_NAMES: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
    "module-info.java",
    "package-info.java",
    "package.json",
    "tsconfig.json",
    "jsconfig.json",
    "mod.rs",
    "lib.rs",
    "main.rs",
    "index.ts",
    "index.tsx",
    "index.js",
    "index.jsx",
    "main.ts",
    "main.tsx",
    "main.js",
    "main.jsx",
    "App.tsx",
    "App.jsx",
    "index.mts",
    "index.mjs",
    "index.cts",
    "index.cjs",
    "App.vue",
    "index.vue",
    "index.html",
    "index.htm",
    "pyproject.toml",
    "setup.cfg",
    "requirements.txt",
    "Pipfile",
    "Pipfile.lock",
    "poetry.lock",
    "uv.lock",
    "go.mod",
    "go.sum",
    "go.work",
    "go.work.sum",
    "composer.json",
    "composer.lock",
    "Directory.Build.props",
    "Directory.Build.targets",
    "Directory.Packages.props",
    "packages.config",
    "packages.lock.json",
    "global.json",
    "CMakeLists.txt",
    "CMakePresets.json",
    "compile_commands.json",
    "meson.build",
    "meson_options.txt",
    "Makefile",
    "makefile",
    "vcpkg.json",
    "conanfile.txt",
    "__init__.py",
    "__main__.py",
    "main.py",
    "app.py",
    "main.go",
    "Program.cs",
    "index.php",
    "main.c",
    "main.cpp",
    "pubspec.yaml",
    "pubspec.lock",
    "Package.swift",
    "Package.resolved",
    "mix.exs",
    "mix.lock",
    "cabal.project",
    "cabal.project.freeze",
    "stack.yaml",
    "stack.yaml.lock",
    "build.sbt",
    "Gemfile",
    "Gemfile.lock",
    "build.zig",
    "build.zig.zon",
    "ols.json",
    "Podfile",
    "Podfile.lock",
    "Cartfile",
    "project.pbxproj",
    "main.dart",
    "main.swift",
    "Main.hs",
    "Main.scala",
    "main.rb",
    "main.odin",
    "main.zig",
    "main.m",
    "main.mm",
];

pub const JAVA_MANIFEST_NAMES: &[&str] = &[
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
];

pub const PACKAGE_MANIFEST_NAMES: &[&str] = &[
    "Cargo.toml",
    "package.json",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
    "pyproject.toml",
    "setup.cfg",
    "requirements.txt",
    "Pipfile",
    "go.mod",
    "composer.json",
    "CMakeLists.txt",
    "meson.build",
    "Makefile",
    "makefile",
    "vcpkg.json",
    "conanfile.txt",
    "pubspec.yaml",
    "Package.swift",
    "mix.exs",
    "cabal.project",
    "stack.yaml",
    "build.sbt",
    "Gemfile",
    "build.zig.zon",
    "build.zig",
    "Podfile",
    "project.pbxproj",
    "ols.json",
];

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

pub fn language_id(path: &str) -> Option<&'static str> {
    if is_manifest_path(path) {
        return None;
    }
    if file_name(path) == "Rakefile" {
        return Some("ruby");
    }
    if file_name(path) == "Jenkinsfile" {
        return Some("groovy");
    }
    match file_name(path).rsplit_once('.')?.1 {
        "md" | "MD" | "markdown" | "MARKDOWN" => Some("markdown"),
        "rs" => Some("rust"),
        "dart" => Some("dart"),
        "swift" => Some("swift"),
        "ex" | "exs" => Some("elixir"),
        "hs" | "lhs" => Some("haskell"),
        "scala" | "sc" => Some("scala"),
        "rb" | "rake" | "gemspec" => Some("ruby"),
        "odin" => Some("odin"),
        "zig" => Some("zig"),
        "m" | "mm" => Some("objc"),
        "py" | "pyi" | "pyw" => Some("python"),
        "go" => Some("go"),
        "php" | "phtml" | "php3" | "php4" | "php5" | "php7" | "php8" => Some("php"),
        "cs" | "csx" => Some("csharp"),
        "c" | "h" => Some("c"),
        "C" | "cc" | "cpp" | "cxx" | "c++" | "cp" | "hh" | "hpp" | "hxx" | "h++" | "H" | "inl"
        | "ipp" | "tpp" => Some("cpp"),
        "java" => Some("java"),
        "kt" | "kts" => Some("kotlin"),
        "groovy" | "gvy" | "gy" | "gsh" | "gradle" => Some("groovy"),
        "ts" | "tsx" | "mts" | "cts" => Some("typescript"),
        "js" | "jsx" | "mjs" | "cjs" => Some("javascript"),
        "vue" => Some("vue"),
        "html" | "htm" => Some("html"),
        "css" => Some("css"),
        "scss" | "sass" => Some("sass"),
        "less" => Some("less"),
        "styl" | "stylus" => Some("stylus"),
        _ => None,
    }
}

pub fn is_source_path(path: &str) -> bool {
    language_id(path).is_some()
}

pub fn is_java_path(path: &str) -> bool {
    language_id(path) == Some("java")
}

pub fn is_kotlin_path(path: &str) -> bool {
    language_id(path) == Some("kotlin")
}

pub fn is_groovy_path(path: &str) -> bool {
    language_id(path) == Some("groovy")
}

pub fn is_jvm_path(path: &str) -> bool {
    matches!(language_id(path), Some("java" | "kotlin" | "groovy"))
}

pub fn is_markdown(path: &str) -> bool {
    language_id(path) == Some("markdown")
}

pub fn is_web_path(path: &str) -> bool {
    is_script_path(path) || is_markup_path(path) || is_style_path(path)
}

pub fn is_package_manifest(path: &str) -> bool {
    PACKAGE_MANIFEST_NAMES.contains(&file_name(path))
        || path.ends_with(".csproj")
        || path.ends_with(".vcxproj")
        || path.ends_with(".cabal")
        || path.ends_with(".podspec")
}

pub fn is_script_path(path: &str) -> bool {
    matches!(language_id(path), Some("typescript" | "javascript"))
}

pub fn is_script_container_path(path: &str) -> bool {
    language_id(path) == Some("vue")
}

pub fn is_markup_path(path: &str) -> bool {
    matches!(language_id(path), Some("vue" | "html"))
}

pub fn is_style_path(path: &str) -> bool {
    matches!(language_id(path), Some("css" | "sass" | "less" | "stylus"))
}

pub fn is_manifest_path(path: &str) -> bool {
    MANIFEST_NAMES.contains(&file_name(path)) || is_named_manifest(path)
}

pub fn is_analysis_input(path: &str) -> bool {
    is_source_path(path) || is_manifest_path(path)
}

pub fn is_entry_path(path: &str) -> bool {
    if matches!(path, "首页.md" | "README.md" | "index.md") {
        return true;
    }
    let name = file_name(path);
    if matches!(
        name,
        "mod.rs"
            | "lib.rs"
            | "main.rs"
            | "__init__.py"
            | "__main__.py"
            | "main.py"
            | "app.py"
            | "main.go"
            | "Program.cs"
            | "index.php"
            | "main.c"
            | "main.cpp"
            | "main.dart"
            | "main.swift"
            | "Main.hs"
            | "Main.scala"
            | "main.rb"
            | "main.odin"
            | "main.zig"
            | "main.m"
            | "main.mm"
    ) {
        return true;
    }
    (is_script_path(path) || is_markup_path(path))
        && name.rsplit_once('.').is_some_and(|(stem, _)| {
            matches!(
                stem,
                "index" | "main" | "App" | "app" | "page" | "layout" | "route"
            )
        })
}

pub fn project_language<'a>(paths: impl IntoIterator<Item = &'a str>) -> &'static str {
    let mut language = None;
    for path in paths {
        if let Some(next) = language_id(path) {
            if language.is_some_and(|current| current != next) {
                return "mixed";
            }
            language = Some(next);
        }
    }
    language.unwrap_or("unknown")
}

pub const NAMED_MANIFEST_GLOBS: &[&str] = &[
    "**/*.csproj",
    "**/*.sln",
    "**/*.slnx",
    "**/*.vcxproj",
    "**/*.cabal",
    "**/*.podspec",
];

pub fn is_named_manifest(path: &str) -> bool {
    matches!(
        file_name(path)
            .rsplit_once('.')
            .map(|(_, extension)| extension),
        Some("csproj" | "sln" | "slnx" | "vcxproj" | "cabal" | "podspec")
    )
}
pub fn is_python_path(path: &str) -> bool {
    language_id(path) == Some("python")
}
pub fn is_go_path(path: &str) -> bool {
    language_id(path) == Some("go")
}
pub fn is_php_path(path: &str) -> bool {
    language_id(path) == Some("php")
}
pub fn is_csharp_path(path: &str) -> bool {
    language_id(path) == Some("csharp")
}
pub fn is_c_path(path: &str) -> bool {
    language_id(path) == Some("c")
}
pub fn is_cpp_path(path: &str) -> bool {
    language_id(path) == Some("cpp")
}
pub fn is_native_path(path: &str) -> bool {
    is_c_path(path) || is_cpp_path(path)
}
pub fn is_polyglot_path(path: &str) -> bool {
    matches!(
        language_id(path),
        Some(
            "python"
                | "go"
                | "php"
                | "csharp"
                | "c"
                | "cpp"
                | "dart"
                | "swift"
                | "elixir"
                | "haskell"
                | "scala"
                | "ruby"
                | "odin"
                | "zig"
                | "objc"
        )
    )
}
/// Build files are admitted as data. Scripts such as setup.py remain Python sources.
pub fn manifest_family(path: &str) -> Option<&'static str> {
    let name = file_name(path);
    if name.ends_with(".csproj") || name.ends_with(".sln") || name.ends_with(".slnx") {
        return Some("csharp");
    }
    if name.ends_with(".vcxproj") || name.ends_with(".podspec") {
        return Some("native");
    }
    if name.ends_with(".cabal") {
        return Some("haskell");
    }
    match name {
        "pubspec.yaml" | "pubspec.lock" => Some("dart"),
        "Package.swift" | "Package.resolved" => Some("swift"),
        "mix.exs" | "mix.lock" => Some("elixir"),
        "cabal.project" | "cabal.project.freeze" | "stack.yaml" | "stack.yaml.lock" => {
            Some("haskell")
        }
        "build.sbt" => Some("scala"),
        "Gemfile" | "Gemfile.lock" => Some("ruby"),
        "build.zig" | "build.zig.zon" => Some("zig"),
        "ols.json" => Some("odin"),
        "Podfile" | "Podfile.lock" | "Cartfile" | "project.pbxproj" => Some("native"),
        "pyproject.toml" | "setup.cfg" | "requirements.txt" | "Pipfile" | "Pipfile.lock"
        | "poetry.lock" | "uv.lock" => Some("python"),
        "go.mod" | "go.sum" | "go.work" | "go.work.sum" => Some("go"),
        "composer.json" | "composer.lock" => Some("php"),
        "Directory.Build.props"
        | "Directory.Build.targets"
        | "Directory.Packages.props"
        | "packages.config"
        | "packages.lock.json"
        | "global.json" => Some("csharp"),
        "CMakeLists.txt"
        | "CMakePresets.json"
        | "compile_commands.json"
        | "meson.build"
        | "meson_options.txt"
        | "Makefile"
        | "makefile"
        | "vcpkg.json"
        | "conanfile.txt" => Some("native"),
        _ => None,
    }
}

pub fn is_dart_path(path: &str) -> bool {
    language_id(path) == Some("dart")
}

pub fn is_swift_path(path: &str) -> bool {
    language_id(path) == Some("swift")
}

pub fn is_elixir_path(path: &str) -> bool {
    language_id(path) == Some("elixir")
}

pub fn is_haskell_path(path: &str) -> bool {
    language_id(path) == Some("haskell")
}

pub fn is_scala_path(path: &str) -> bool {
    language_id(path) == Some("scala")
}

pub fn is_ruby_path(path: &str) -> bool {
    language_id(path) == Some("ruby")
}

pub fn is_odin_path(path: &str) -> bool {
    language_id(path) == Some("odin")
}

pub fn is_zig_path(path: &str) -> bool {
    language_id(path) == Some("zig")
}

pub fn is_objc_path(path: &str) -> bool {
    language_id(path) == Some("objc")
}
