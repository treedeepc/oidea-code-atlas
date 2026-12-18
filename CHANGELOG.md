# Release Notes

## 0.1.51 · 2026-12-18

- Learning Workshop is now an independent plugin. Its Atlas tab introduces offline study, classroom teaching and course authoring via MCP.

## 0.1.50 · 2026-12-18

- Renamed the course menu and landing page to 学习工坊 (Learning Workshop). Existing English and Rust progress is preserved.

## 0.1.49 · 2026-12-18

- Analyze Markdown from the project tree or editor tab. Follow outgoing links and backlinks to their source passages, including relative links, reference links and wiki links.
- Read YAML titles, dates, aliases and tags. Connect notes through shared tags and resolve unique wiki aliases within a batch.
- Browse an offline daily history calendar with source links and optional AI research. Jump to English or Rust lessons by stage.
- Renamed the reading and history tabs to 材料阅读 and 史海拾贝 while keeping existing progress, bookmarks and reflections. Added a guide to using Document Vault and Markdown Exporter with Atlas.

## 0.1.48 · 2026-12-18

- Open plain text from the project tree with Atlas: Read. Detect GBK, GB18030, Big5 and common Unicode encodings, or choose one manually. PDFs, Office files and ebooks open through the host viewer.
- Explore a novel’s full character network. Each character has a distinct color. Highlight the current cast or select a legend entry to emphasize AI relationships, local estimates or mentions in the same sentence. Other connections and characters fade. Select the same entry again to reset. Drag nodes and zoom. Expand the map or the analysis pane independently. Improved name detection filters out more objects, actions and descriptions.
- Right-click a character in the sidebar or full-window map to mark a mistaken identification. The name and its connections stay hidden for that book after reopening or running AI analysis again. Restore entries from the map toolbar. The original text and AI notes stay intact.
- Review relationships with AI for one chapter or the whole book. Lines show relationship labels such as mentor and student or allies. Select a line to see how the relationship develops and jump to the cited passages. Corrections use cited passages and preserve evidence from other chapters. Preview the request count, stop and resume a book review. Improved the spacing of the checkbox for reviewing completed chapters again. Optional web research can suggest a topic from the title and chapter.
- Bookmark paragraphs, jump back to them and write private chapter reflections in a collapsible pane. Fixed bookmark creation in sandboxed plugin views. Bookmarks and reflections are stored locally, separately from reading progress, and excluded from model requests.

## 0.1.47 · 2026-12-18

- Switch between novels, history and language study from the reading menu. Explore character relationships, plot timelines, foreshadowing, character development and worldbuilding.
- Browse 43 entries on Chinese history and 50 on world history. Compare periods and trace people, causes and consequences.
- Study English or Rust through 36 lessons per course across six stages, with examples, practice and review. English lessons include read-aloud practice.
- Import material or use your configured AI service to research public topics. Review sources, run batches and use native DeepSeek search. Progress and analyses are saved locally. Retry failed citation checks with saved research.
- Read Markdown supplements with a single title and a flexible reading area. Drag the divider to resize the notes pane or double-click to reset it.

## 0.1.46 · 2026-12-17

- Preview Markdown notes before saving. Expand the reading pane across the workspace or drag it past the former 720 px limit.
- Show the latest AI request by default and group older unfinished tasks. Use the IDE status bar to continue requests waiting for network access.
- Keep the project analysis menu visible while analysis runs. The tool window is now titled Code Atlas.

## 0.1.45 · 2026-12-17

- Keep the graph in place when opening or closing the reading panel.
- Click an expanded parent to select it and its visible direct children. Ctrl-click or Command-click to add or remove a group.
- Hide or restore links between the project and external dependencies from any node's context menu. Save the view to retain this preference.

## 0.1.44 · 2026-12-17

- Fit long labels and source comments before showing the graph after directory or reading views. Recheck widths when the graph becomes visible or fonts finish loading.

## 0.1.43 · 2026-12-17

- Browse matching directories, files and symbols by physical path. Inspect cross-directory links and open a graph scoped to the current branch.
- Filter by field, matching mode and context. See ranked matches, highlighted evidence and loaded coverage. Search verified project files in batches and jump to the first matching line.
- Restore a draggable navigation scrollbar, progressive loading and scroll position during preview.

## 0.1.42 · 2026-12-17

- Keep Back and Forward inside Atlas across tabs and nodes. Use the context menu, Alt plus an arrow key, or mouse side buttons.
- Reserve space for both dropdown arrows and keep the map controls accessible when the toolbar wraps.
- Fix OVERVIEW_SOURCE_COVERAGE after directory analysis. Sample project entry points before generating the diagram and retain the saved view, task history and previous architecture cache.

## 0.1.41 · 2026-12-17

- Explore project entry points, node responsibilities and business flows with source references.
- Add focus filters, semantic zoom, reading history, colored groups, impact analysis, project questions and static data-flow hints.
- Support batch explanations and model-guided layouts. Align architecture prompts and verify short citation IDs against the original request before updating cached diagrams.

## 0.1.40 · 2026-12-15

- The host must declare mcp.project-root-isolation.v1 at activation. Without it, atlas_status reports isolation unavailable and all other MCP calls are denied. The canvas and menus remain available.
- Add seven live workspace MCP tools for paginated queries, analysis tasks, graph traversal, navigation, reading records, project data and AI requests. Keep credentials and authorization decisions in the IDE.

- Extend the host MCP provider with project status, isolated disk-file analysis, direct callers and callees, plus filtered, exact and paginated symbol queries. Existing query fields and the legacy context/result-submission tools remain available.
- Reuse the language engine through a private bounded memory graph. Source hashes, build inputs and analysis settings bind snapshots; stale pinned queries fail, unpinned queries can refresh, and status checks freshness without parsing.
- Add `resetScope` to replace the private working set after a limit or missing/excluded input. Failed replacement preserves the old cache. MCP reads do not change the canvas, notes, running analysis tasks or persistent archives.
- Keep project coverage explicitly incomplete, report inventory as a lower bound, retain candidate-call evidence, and count only successfully analyzed source files. Oversized optional lock context is reported without blocking a small source file.
- Require the accompanying host MCP single-root isolation patch, using the existing WIT/SDK. Document actual stdio configuration, limits, pagination and the separate native / Wasm / external-HTTP verification scope in [MCP Phase 1](docs/mcp-phase1.md). See [workspace tools](docs/mcp-workspace.md) for live operations.

## 0.1.39 — One Save Action for Model and Analysis Settings

- The Analysis & AI dialog now has one bottom Save configuration action. With a project open, it saves the global model configuration and the current project's analysis settings together; without a project, the same action saves the global model configuration.
- A fully confirmed save uses the concise success message “保存成功” (Saved successfully). Validation errors, partial failures, and edits made while a save is pending keep their accurate status and retry information.
- Removed the separate analysis-save button and copy suggesting independent saves. The explicit sandbox-compatible click handler, project/revision checks, secret retention, and unsaved-draft protection are preserved.

## 0.1.38 — Model Settings Save Actions and Archive Feedback

- Fixed saves blocked by the IDE sandbox's native form restrictions for model settings, notes, reading records, and manually accepted AI results. Save buttons now invoke their existing handlers directly, preserving validation and confirmation. Enter saves single-line model fields, while multiline content keeps normal line breaks.
- IDE Agent mode shows only the host Agent controls. Compatible API mode shows the endpoint, model, and key fields. Switching modes preserves drafts, and the lengthy API help paragraph has been removed.
- Inactive API drafts no longer block saving Agent or disabled mode. API mode continues to validate its endpoint and model, while all modes retain field safety checks and the existing secret-save behavior.
- Global settings replies now update the visible fields when another window changes the active model mode.
- Completed archives no longer reopen a working-window limit dialog because of historical preview diagnostics. Current budget failures and genuine source or coverage limitations remain visible.
- Windows archive paths affected by OpenIDEA's long-path prefix comparison need the separate host fix; the plugin preserves existing archives.

## 0.1.37 — Multilingual Analysis and Global Model Settings Fixes

- The plugin description, complete changelog, and native “Analyze Current” actions now support English and Chinese and follow the IDE interface language.

- Added analysis support for Python, Go, PHP, C#, C, C++, Objective-C, Dart, Swift, Elixir, Haskell, Scala, Ruby, Odin, and Zig, covering source discovery, structure and relationship parsing, context-menu actions, AI context, and batched archives. Static analysis does not require AI configuration.
- Model settings are saved globally for the plugin, independently of projects and analysis budgets. Writes are read back and verified, with explicit in-progress, success, failure, and partial-success feedback. Configuration is read again when switching projects, reopening Settings, and before starting an explanation.
- Fixed an empty default mode in global configuration on first use. Missing keys and read failures now produce clear messages while preserving valid configuration and drafts for retry.
- Fixed ordinary AI explanations and requests resumed after authorization being interrupted by the normal invocation budget of approximately 5 seconds while waiting for response headers. Connections now use the public background-task API with a 30-second wait limit, preserving existing streaming, cancellation, and result-saving constraints.
- AI prompts now follow the actual source languages instead of treating non-Rust projects as Rust. Actual component tests have passed for global configuration readback across processes and for slow Chat / Responses connections, streamed results, disk persistence, and project isolation. Authentication with a real model service still requires a valid key.
- Expanded the local recommendation candidate to 123 entries. Full marketplace recommendation matching requires both expanded official registry rules and the accompanying OpenIDEA host patch. As of 2026-12-14, the official registry accepts at most eight exact paths and no glob patterns; Atlas's official entry lists only the Rust markers `Cargo.toml` and `Cargo.lock`. Objective-C++ currently covers the Objective-C/C subset; see the project's support documentation for other static semantic limitations.

## 0.1.36 — Compatibility with Standalone Window Message Routing Fixes

- Standalone and floating window actions no longer depend on an experimental callback. Atlas buttons hand off the reading view with the command. Switching or closing through native menus does not wait for Atlas, so unsaved drafts may be lost.
- Cross-window data and theme synchronization still require a host containing the OpenIDEA #10019 fix.

## 0.1.35 — Explanation Feedback, Cross-Window Views, and Directory Archives

- Global model configuration is read back and verified after saving. Host key status is shown, and explanation buttons provide submission, failure, and timeout feedback.
- Switching windows preserves directory sidebar visibility, collapsed groups, the selected note, and saved reading records. In older IDE builds without the accompanying message bridge, Atlas explains the limitation and keeps the docked view when standalone or floating actions are requested.
- Complete directory archives distinguish on-demand loading from unparsed files, with separate file progress, diagnostic counts, and per-batch relationship limits.

## 0.1.34 — Combined JVM Analysis and Window Fixes

- Added syntax-tree analysis for Java, Kotlin, and Groovy, integrated with directory discovery, on-demand reading, source navigation, context-menu actions, AI context, and batched archives. Supports ordinary source directories and Maven / Gradle projects; Gradle Kotlin DSL build manifests are handled separately.
- The three languages share module identities and extract types, functions/methods, constructors, fields/properties, imports, inheritance, implementations, type references, and call candidates with uniquely identifiable targets. Cross-language relationships are resolved after all declarations are extracted, so analysis order does not affect results. Dynamic dispatch, reflection, annotation processing, and ambiguous overloads remain unknown.
- Build manifests provide only static package names, versions, and direct dependencies. Atlas does not run Maven / Gradle or project scripts; .gradle caches and build output are excluded by default. Groovy source extensions, ordinary .gradle scripts, and Jenkinsfile can all be discovered and read.
- Source anchors preserve original byte ranges, UTF-16 positions, content fingerprints, and unsaved editor state. Parse failures retain diagnostics rather than pretending symbol analysis succeeded. Entire-project archives record errors and continue scanning; directory tasks do not commit failed batches, and budget truncation retains checkpoints. Analysis cache semantics have been upgraded to prevent reuse of older language results and resume checkpoints.
- Pinned java-lang 0.6.0, ktrs 0.5.1, and tree-sitter 0.27.2 / Groovy grammar 0.7.0. Added WASI SDK build configuration; the OpenIDEA SDK / CLI baseline remains 0.1.60.
- Fixed repeated sharding when structural edges had already filled the relationship budget, preserving the correct budget-stop reason and structured evidence. Updated regression assertions for adaptive batches and SDK Mock behavior.
- Merged 0.1.33's self-contained release page and cross-window handoff of the current reading view, together with earlier fixes for dynamic batches, relationship shards, and actual usage. Full native floating / standalone window support still requires an OpenIDEA build containing the accompanying host patches.

## 0.1.33 — Preserve the Current Reading View When Switching Windows

- Switching window modes preserves the current reading view and keeps temporary state separate from manually saved views. Selection, filters, zoom, and pan no longer revert to the last manually saved values.
- Temporary state is held only in the current project session and is checked against the project and map snapshot. Switching windows does not automatically save configuration, overwrite a manually saved view, or run analysis again.
- Retains the self-contained page resources from 0.1.32. Full floating and standalone window support still requires an IDE build with the accompanying message-bridge fixes. The host communication issues in the original 0.1.60 release cannot be resolved by upgrading the plugin alone.

## 0.1.32 — Standalone Window Page Resource Compatibility

- The release page is now self-contained HTML: four stylesheets are combined and all JavaScript modules are bundled, removing reliance on iframe CSS/JS subresource requests. Development sources remain separate, with generation and staleness checks in the build script to prevent new windows from showing only an oversized black icon.
- Aligned the public API requirement to 1.23 for the pinned v0.1.60 SDK. The official host-injected message bridge and iframe sandbox are retained.
- Fixed the browser regression server omitting the relationship pagination script, and added checks for detached-window resource failures, handshakes, and switching out and back.
- Host dependency: in OpenIDEA 0.1.60, plugin message listeners and reply origins do not fully follow detached windows. This package fixes page resource loading; complete floating/standalone window interaction also needs the accompanying host communication fixes. A visible window or an accepted command alone does not establish that it works.

## 0.1.31 — OpenIDEA 0.1.60 Window Actions

- Upgraded the SDK to v0.1.60 and added a native floating window action, alongside standalone window and restore-docking actions that invoke fixed host operations.
- Requests remain bound to the current project and check the ide.commands permission. A returned status only means the host has received the request.


## 0.1.30 — Actual Usage, Dynamic Batches, and Relationship Shards for Individual Files

- Fixed all "Actual Usage" values appearing as unrecorded in the entire-project analysis budget dialog. Existing cumulative statistics are read from the archive for the same project, task, and snapshot. The table separates cumulative retained usage, cumulative archive limits, and current settings. Per-batch working-window limits and the observations that triggered them are explained separately, avoiding misleading "budget increased" messages from comparing a 4 MiB internal window with a 256 MiB cumulative setting.
- Dynamic batches now account for node counts, relationship counts, and serialized byte pressure in the graph actually committed. Oversized batches shrink across invocations, then gradually grow after repeated successful batches with headroom. Actual input and output admission checks remain in force; estimates do not increase budgets.
- A single file with many relationships can advance through relationship shards while retaining stable node and relationship identities. A file is not treated as complete merely because a batch has shrunk to one file that still exceeds the internal relationship window. The archive and completion index are published together only after all shards for the file have been validated. Failures or interruptions preserve previously committed results, and resuming does not double-count them.
- Reading an individual file's archive shows "Relationship Shard 1 / N", with actions for the next shard and returning to the first. Pagination uses cursors returned by the host and replaces the current working graph. Duplicate clicks are blocked during processing, Next is disabled on the last page, and stale replies are rejected after a project, file, or snapshot change.
- Missing usage remains unknown and is distinguished from a real zero. Ordinary on-demand slices, rejected candidates, observations at the current batch limit, and committed cumulative results are measured separately; estimates are not presented as actual retained usage.
- Completed targeted regressions, four sets of actual Wasm cases, and local signed-package checks. Runtime for the fixed 104-target case was broadly unchanged; the 401-lightweight-target case dropped from 54 invocations to 24. See `docs/verification-0.1.30-2026-12-14.md` for the actual test scope, component hashes, performance differences, and limitations. This version has not been published to the remote marketplace.

## 0.1.29 — Batched Analysis, Canvas Multiselection, and AI Configuration Fixes

- Fixed fallback script-package and project nodes changing names across batches of mixed Rust and JavaScript analysis depending on whether Cargo manifests were present, which incorrectly reported stable-identity changes in the archive. Actual Cargo/npm package names still come from manifests.
- Versioned analysis semantics, checkpoints, and on-demand caches together so old results are not mixed with new rules. After an update, incompatible checkpoints are detected automatically and a one-time reanalysis is requested. Old caches, configuration, notes, and reading records are preserved; opening the plugin does not automatically start an entire-project scan.

- Fixed directory and entire-project scans treating transitive dependency context reaching a per-batch boundary as failure of the whole operation. Target files and their nearest package and language configuration take priority. Limits on optional neighbors are recorded as incomplete coverage while subsequent targets continue; unread cross-file relationships remain unknown.

- Fixed entire-project scans pausing after the first two package entry points. Each batch emits internal relationships only for target files; recursive dependency context supplies declarations and export indexes, while cross-file references are retained. A neighbor's complete relationships are archived when it becomes a target. The relationship working window and host execution budgets are unchanged.
- Only fully processed target files update the archive read index, preventing later context slices from overwriting completed files. Reopening preserves the same task's pause reason, budget evidence, and attempted count. The UI distinguishes the internal working window from cumulative archive capacity.
- Hardened cycle traversal: cyclic imports, re-exports, and recursive calls preserve actual relationships with deduplication. Re-exports now have a shared work limit. Rust checks token-group depth before parsing and limits module-scope depth, returning diagnostics when limits are exceeded.
- Replaced the running-status dot with a red stop icon, supporting clicks, keyboard access, and narrow screens. It shows a stopping state while awaiting cancellation confirmation and prevents duplicate requests.
- Added Ctrl / Command-click multiselection and drag selection on empty canvas space. Dragging selected nodes together preserves their relative positions and moves connections with them, with cancellation rollback and layout saving.
- Removed the separate Save Key button. Saving configuration submits the address, model, and key together, with explicit success feedback. Partial failures preserve the draft and synchronize the revision that took effect, allowing a direct retry. Keys are written only to the host secret service. AI-only configuration changes preserve the current map and analysis progress.
- Unified how the settings draft and effective backend are displayed. Saving AI as disabled also disables node explanations, reading-guide explanations, and architecture generation. Switching projects continues to reuse the saved global backend. If another window changes the global model, the old request's cancellation state is saved before its handler is closed, avoiding a UI that remains in progress after the backend has stopped.
- Added aggregate AI explanations for directories, modules, packages, and build targets. Unread directories prepare only bounded representative source and actual manifest evidence; ordinary invocations do not parse them recursively. Results, references, and notes retain distinct scope identities and actual coverage, with source-version checks.
- Added an isolated Wasm regression for a fixed 104-file entire project, using the same actual component and original host budgets as the existing 40-file directory regression. Added an entire-project regression that selects current source by exact commit. The signed package is for installation acceptance testing only; this version has not been published.

## 0.1.28 — Directory Analysis Cost and Automatic Configuration Upgrades

- Reduced-batch retries for directories and entire projects now advance across invocations, analyzing one candidate batch per round and remembering the actual batch size accepted by the current task. Uncommitted retries preserve the cursor, input ledger, and committed archive prefix, allowing cancellation and source changes to take effect between retries.
- Optimized eviction from a full Rust candidate-relationship pool. Ordered indexes by file, relationship category, and caller identify eviction candidates on demand, reducing repeated full-pool scans and array movement while retaining existing fairness, relationship priorities, and result order.
- Reserved separate buffer headroom for Rust relationship candidates carrying parsing context and complete source identities. This fixes directory tasks reaching candidate-pool limits even when the final graph is within budget. Final graph, cumulative capacity, and host execution budgets remain independently checked. The on-demand slice cache version was upgraded so explicit rereads rebuild old slices.
- Increased the bounded relationship working window from 2 MiB to 4 MiB and the total working graph from 8 MiB to 12 MiB. Slice reads, directory attachment, map merging, and display validation use consistent checks. Cache-record wrappers have separate headroom; source input windows and host budgets are unchanged, and smaller user budgets continue to apply.
- Full state and incremental progress now agree on completed counts, attempted counts, and actual batch size, preventing values from dropping after refresh.
- On the first project open or Atlas refresh after an update, old configuration is migrated and saved automatically. Complete historical default budget combinations are recognized, while custom settings are preserved. A separate configuration version prevents explicitly saved small budgets from being migrated repeatedly. Failures show their reason, and refresh can retry within the same plugin instance once writes become available again. Source bindings, notes, and historical results are unchanged.

## 0.1.27 — Hierarchical Maps and Source Navigation Fixes

- Fixed directory focus and upstream/downstream views flattening deeply nested files. Directories, packages, modules, and groups retain separate nodes. Expanding shows only the next level; collapsing hides descendants while retaining their expansion state. Directory reading follows the actual path structure, while package, target, and module reading preserve the code's semantic hierarchy.
- When the canvas reaches its node display limit, necessary ancestors of displayed nodes take priority so directories do not disappear after source files fill the quota. Collapsed relationships project onto the corresponding visible nodes, retaining their original direction and source evidence. Expanding structure does not implicitly start recursive analysis.
- Go to Source carries the complete source anchor shown to the user. Navigation remains allowed when analysis of other files updates the overall graph snapshot but the target source is completely unchanged. Changes to file contents, position, package identity, configuration, or other source details still invalidate the old position. Notes and AI operations retain their original snapshot checks.
- Source requests that are actually stale show a specific reason. The next explicit reselection can reread the current file without replaying the old navigation. Late navigation errors no longer overwrite the new context after a project, selection, or map change.

## 0.1.26 — Sharded Capacity Expansion and Canvas Reading Interaction

- Changed both the recommended defaults and permitted maximums to 100,000 files, 500,000 nodes, and 2,000,000 relationships, updating frontend/backend validation, form ranges, and task-checkpoint total validation. Complete historical default combinations migrate automatically; custom configuration and budget evidence in historical graphs are preserved.
- Detects the host's 10,000-item boundary for a single file-discovery call. After processing the discovered list, Atlas explicitly reports "File discovery limited; total project size unknown" instead of claiming complete project coverage.
- Nonfatal task notices close automatically after about 8 seconds, pausing on hover or keyboard focus. After dismissal or timeout, heartbeats from the same task do not reopen them; a new task can show a notice again. Long text does not crowd out the close button. Budget-stop state, the retained graph, and detailed evidence remain available.
- Default capacities are now 4 MiB per file, 512 MiB cumulative source, 256 MiB each for nodes and relationships, and 768 MiB for the total graph. Permitted maximums are respectively 8 / 1,024 / 600 / 500 / 1,536 MiB. Complete historical recommended combinations migrate; custom capacities are preserved.
- Directory and entire-project results are archived in batches, with deduplicated accounting based on stable record identities and actual input evidence. Per-batch input and working-graph sizes are limited separately. Saved results are read by file and checked against source. The page distinguishes cumulative analysis from currently loaded data; a working-graph projection is not misreported as a cumulative budget shortage. Capacity accounting and boundaries that still require host support are documented in docs/large-project-capacity-plan.md.
- Double-clicking a node on the ordinary canvas focuses it; double-clicking on the maximized canvas still opens details. The first click keeps the node in place when expanding the reading sidebar so the second click does not miss. Node context menus now include Focus, Upstream, Downstream, Keep Node, Hide, and Reading Guide, with keyboard support and scrolling in narrow windows.
- Fixed maximized styles forcibly hiding the reading guide. Expanding, collapsing, and leaving maximized mode preserve the route, input, and current step. Dismissed notifications do not reappear from old state, while an identical error from a new user request can still be shown.

## 0.1.25 — Current-Scope Language and Native Analysis Action Fixes

- The toolbar now identifies languages from the current map's directory, package, or file scope, including pending file listings and loaded source. Returning to the project map shows the project's discovered languages. Callers outside the scope and third-party libraries are excluded from current-scope statistics.
- Language indicators distinguish "Loaded" from "Pending Parsing" rather than treating extension recognition as completed parsing. Fixed scope retention after finishing a directory level, Windows absolute/relative path deduplication, and Rust file-focus counts.
- Fixed host deduplication overwriting "Atlas: Analyze Current" entries for directories and Cargo/npm package manifests in the native project tree. Source and scope actions now use separate contribution keys, preserving existing command titles and language coverage.

## 0.1.24 — Frontend Language Analysis and Relationship Reading

- Added AST analysis for JavaScript, TypeScript, JSX, and TSX: functions, classes, methods, types, imports/exports, static calls, and inheritance. Supports common module extensions, CommonJS, and in-project `baseUrl` / `paths` mappings. Dependency identities come from `package.json` declarations; declared ranges are not presented as installed versions.
- Added React function components, class components, common wrappers, Hook calls, and JSX component-use relationships. Component rendering has a distinct relationship type, integrated with filtering, reading routes, upstream users, and AI reading context.
- Added analysis of ordinary script, script setup, static template component references, and embedded styles in Vue single-file components. All nodes and relationships retain original byte positions, line numbers, and content hashes. Template interpolation strings do not produce false HTML elements or component relationships.
- Added HTML element structure and script/style resource references. CSS supports selectors, custom properties, and imports. In this release, Sass/SCSS, Less, and Stylus support literal dependencies, source reading, and AI explanations; Atlas does not run preprocessors or infer compiled styles.
- Extended file, directory, entire-project, incremental, and checkpoint-resume analysis to these languages. On-demand dependency completion preserves the reference's language and reads the necessary configuration context, avoiding confusion between scripts and styles with the same name. Updated cache revisions and configuration-source checks for mixed Rust and frontend projects.
- Updated language statistics, node icons, relationship filters, plugin menus, capability descriptions, third-party dependency declarations, and regression cases. Dynamic dispatch, template expression evaluation, complete TypeScript type checking, and build-tool resolution remain explicit static-analysis boundaries.
- The relationship legend supports highlighting and resetting by type. Candidate relationships retain distinct visual markers; component use, imports/exports, and inheritance follow the same filtering and highlighting rules.
- Clicking a relationship line on the code map shows its type, start/end, arrow direction, confidence, evidence, and source location in the right reading sidebar. Collapsed projected relationships can reveal a bounded list of original endpoints. Double-clicking a connection in the maximized canvas opens a relationship-details dialog; closing it keeps the canvas maximized. Node selection and unsaved note drafts are unaffected.
- Added direction explanations for imports, exports, and inheritance. Expanding or collapsing endpoints updates relationship details with the current endpoints and aggregate counts.
- Fixed selecting a line in maximized mode increasing the status bar height, moving the connection and preventing a double-click. The maximized canvas still fills the available area when the reading guide opens on narrow screens.

## Unreleased — Layered Parsing, Resumable Scans, and Wasm Memory Protection

- "Analyze Entire Project" is now a submenu with explicit "Continue Analysis" and "Restart Analysis" choices. Resuming requires a valid match for the project, configuration, staging graph, and original cursor. After plugin recovery, ready reads only the directory listing and does not start analysis implicitly. Hashes of files read before the pause must also be verified again.
- Reduced entire-project analysis batches to 8 source files, with 9/12 MiB compaction safeguards for the staging graph. When the memory-protection threshold is exceeded, project, package, module, and file structure are retained. Detailed symbols and call relationships are left to on-demand parsing to avoid another host 256 MiB Wasm trap.
- Batch progress returns only paths of files actually parsed. The map first shows "Parsed · Pending Integration", then synchronizes code relationships when the final graph is complete. A lightweight background status heartbeat every 15 seconds detects Wasm restarts, and stale stop buttons synchronize with the host's terminal state.
- Added "Parse Current" to node context menus. File and code nodes read only their source file; directories read only immediate child Rust files, without recursing into deeper directories. Layered results reuse the bounded .atlas cache and cumulatively merge relationships that can be confirmed. Snapshots from older versions are not silently mixed in.
- Added regression cases for checkpoint recovery, reuse across layers, and Wasm restart state. The new interactions explicitly do not automatically publish the plugin, push to GitHub, or create a Release.

## 0.1.22 — On-Demand Analysis Integration Regressions and Source Recovery After Reload

- `ready` continues to list actual directories without automatically reading source. Existing core integration fixtures now explicitly read target files through the public `analyze-scope` API, with separate tests for the directory-listing semantics of `ready`.
- Cases that need module identities and actual budget evidence explicitly start entire-project analysis and advance timer tasks. Assertions for refresh, file focus, empty directories, limits, and source bindings follow the new on-demand state machine, restoring regression coverage of the core flow.
- Fixed single-file source verification for IDE Agent replies after host reload. Limited target-file evidence is restored only for already authorized requests awaiting a result, while the original request's graph snapshot, source anchors, content hashes, and project identity are still strictly compared. This does not trigger an automatic repository-wide scan.
- Retained actual end-to-end assertions for network authorization, cancellation, late replies, keeping keys off disk, and MCP source verification.

## 0.1.21 — Directory Browsing and Automatic Batched Analysis

- Ordinary directory selection, expansion, and collapse only browse the actual file structure; pending files are still read on demand. Explicitly clicking "Analyze This Directory" or the native directory/package action "Atlas: Analyze Current" starts a background task once. The host advances batches automatically, without repeated "Next Batch" clicks.
- Directory analysis is strictly limited to the selected directory and necessary Cargo and ancestor-module context, with at most 16 target files per batch and cumulative display of completed results. Stopping, source changes, failures, or limits preserve the committed prefix. Attempted batches that were not retained do not count as complete.
- Directory tasks explicitly use saved cumulative analysis budgets, while ordinary file slices retain smaller scope limits. Budget-rejected candidates and actual usage of the retained graph are shown separately. Earlier results are not discarded to make room for later batches.
- Per-batch maps use incremental messages bound to the project, task, and source snapshot, followed by full state at completion. A missed increment triggers only current-state synchronization. Old timers and late messages do not resume new tasks, and reopening the plugin does not automatically resume directory scans.
- Preserves directory focus, subsequent user selections, reading position, and unsaved input. Budget or per-batch relationship-buffer limits are explained inline; ordinary browsing does not repeatedly open limit dialogs.

## 0.1.20 — On-Demand Dependency Scope and Actual Budget Usage

- On-demand expansion and architecture entry-point preparation now construct only the direct dependencies of the package containing the source being read, instead of laying out the entire transitive dependency network from Cargo.lock. Lockfiles still verify actual versions, origins, and original source evidence. Manual entire-project analysis retains complete dependency semantics.
- Budget details show actual usage, the limit for this operation, and the current effective limit separately. Usage is bound to the current project and source snapshot, measured from actual inputs and the analysis slice before the directory listing is attached. Missing fields in old data are shown as unrecorded; lower bounds from attempts that reached limits are not presented as final retained usage.
- Node and relationship data budgets measure complete JSON arrays, including brackets and separating commas. The initial directory view and the current on-demand limits shown after failure are also calculated directly from saved configuration, without borrowing the entire-project graph's budget.
- On-demand limits use a persistent inline notice with an explicit action for details. Repeated expansion no longer opens dialogs automatically or takes focus. Limits remain accessible in the maximized map.
- Distinguishes normal partial coverage during on-demand reading from an actual budget limit. Architecture sampling states that the denominator is the currently parsed source and provides limited excerpts, preventing 16/16 from being mistaken for coverage of the entire project.
- Added dependency-policy version checks to on-demand caches so old slices do not keep reusing the earlier whole-lockfile dependency graph. Discovered-input counts include context actually read, such as Cargo.lock. Cache hits verify the current directory coverage counts.

## 0.1.19 — Recover On-Demand Clicks After Reload

- Fixed recovery from `NO_GRAPH` when clicking a node after the host reloads the plugin while the page still shows the old map. Atlas first synchronizes the actual current directory, then maps the same reading selection to the new node and reads it on demand.
- Recovery is associated with the project, directory, and user selection. Changing selection does not jump back to the old node, and failures do not retry indefinitely. AI requests, writes, and entire-project analysis require a new explicit user action.
- Directory placeholder nodes use a directory icon and actual path, without displaying package identities that have not yet been parsed. The full product name remains Code Atlas.

## 0.1.18 — On-Demand Analysis by Default and Actual Task Progress

- Standardized the full name in the plugin overview and product documentation as Code Atlas.
- Opening the workspace first shows actual directories and files, without reading an old full graph or automatically parsing the entire repository. Clicking a file or directory reads the required scope; further directory pages require an explicit user action.
- Each page of on-demand parsing includes at most 16 target Rust files, or 32 Rust files plus 8 Cargo manifests or lockfiles including necessary context. Small cached slices are reused after checking actual source and configuration, without changing the source versions of existing notes.
- Entire-project analysis now has a separate button. It first returns a small acknowledgement, then pushes only task progress while running. The existing map is preserved until it is replaced on completion. Added Stop Analysis; reopening the plugin does not automatically restore an old full-analysis task.
- Fixed the mismatch where a button recovered after an acknowledgement timeout but the "Analyzing" state did not end. Progress is checked against the project, directory, request, and task; late replies and timers from an old task cannot overwrite a new one.
- Architecture generation prepares entry-point evidence on demand across the main source areas, without waiting for entire-project analysis. It first validates model and key configuration, preserving source verification, streaming, and successful-result caching. Failure messages explicitly show the time of the last request.
- Architecture evidence lookup performs full matching only for the bounded set of requested sources, reducing repeated work on large graphs. Public host task budgets cover preparation, connection, result validation, and saving, while retaining cancellation.
- Increased recommended entire-project budgets to 10,000 files, 2 MiB per file, 128 MiB of source, 50,000 nodes, 250,000 relationships, and 44/16/64 MiB of node/relationship/total graph data. Known historical default combinations are recognized and custom values preserved. Actual budgets of old graphs, effective on-demand limits, and entire-project settings are distinguished.
- Optimized counting and eviction in the candidate-call pool while preserving candidate semantics. Batched full-analysis snapshots include actual source slices so content changes within the same file list cannot reuse an old snapshot.

## 0.1.17 — Code Reading Guide

- Upgraded "Reading Paths" to the "Code Reading Guide", with default routes for tracing entry points, core calls, data-access clues, and external calls. Step-by-step reading does not require AI configuration.
- Custom routes support searches by function name, fully qualified name, and file path. Choose a start and end point explicitly; symbols with the same name retain separate identities. Searches follow actual directed call edges.
- Each step shows reading focus, evidence for adjacent calls, and candidate notices, with Previous, Next, source navigation, AI explanation of the current step, and AI explanation of the whole route.
- "Write Reading Summary" prefills the route title, steps, constraints, verification clues, and questions to confirm, retaining existing version bindings. AI explanations can still be added to notes.
- AI context preserves the order of selected sources and prioritizes call evidence between adjacent steps, preventing structural containment edges or repeated calls from crowding out route information.
- One-way route searches are limited to 15 calls and 5,000 nodes. AI explanation of an entire route supports at most 16 steps with source. Static-candidate notices, external-package boundaries, and incomplete-coverage information are retained. Missing steps in a partial graph remain pending loading, and evidence is checked again after snapshot updates.

## 0.1.16 — Source Navigation Entry Labels and Type Icons

- Moved the "Entry" label from the right side of a navigation row to immediately after the source name, while keeping the node type aligned to the right. Long names can be truncated without covering the label.
- Replaced target, file, module, and function icons with consistent IDE-style outline SVGs, retaining node-type colors that adapt to the theme.


## 0.1.15 — Required Architecture Streaming and Clearer API Key Wording

- Architecture requests explicitly use `stream=true` and require the server to return `text/event-stream`. If a compatible service ignores streaming and returns a single JSON response, Atlas shows `AI_STREAM_REQUIRED` rather than falling into the previous non-streaming 2 MiB buffer limit. Individual node explanations still accept JSON.
- During project architecture generation, Atlas directly displays Agent SSE text increments and the received character count. This is a live preview only: incomplete JSON is not treated as a validated architecture or saved result. Existing successful diagrams remain readable.
- Changed "Store in Host" to "Save Key" in the independent API settings, with an explanation that OpenIDEA stores the key securely for use across all projects. Error and success messages use the same plain language.


## 0.1.14 — Large-Project Batched Analysis and Upstream/Downstream Reading Fixes

- Replaced synchronous source scanning for large projects with host Timer-driven batches of 32 files. Cursors and staging graphs are persisted so analysis can continue after a plugin instance restart. Coverage counts unique files.
- Keeps the displayed map separate from the new staging graph during batching, preventing upstream and downstream relationships from disappearing when the first 32 files replace the old graph. The new graph is published only when complete.
- Each batch receives bounded Cargo manifests and module entry points again to restore actual module scope. Cross-batch call candidates with unique static paths are completed conservatively; unresolved dynamic relationships are not invented.
- Automatic retries pause after batch execution fails or source changes, preserving the old graph and reading records. The status bar shows progress, partial coverage, or a paused state.
- Fixed all Go to Source operations being rejected while a project awaited updates. Target-file hashes are checked independently: unchanged files can still be opened, while changed content still rejects stale locations.
- Changed the architecture overview's empty-state description to: "The Agent will organize modules by responsibility, explain the main dependencies, and attach source evidence to each conclusion."


## 0.1.13 — Consistent Tool Window Icon

- Replaced the host's default plug icon for the right-side tool window with a gray Atlas outline icon (`web/toolwindow-icon.svg`). It uses `currentColor` to match other IDE toolbar icons; the marketplace icon remains blue.

## 0.1.12 — Medium-Project Defaults, Large-Project Limits, and Global Model Configuration

- Recommended defaults for medium projects: 5,000 files, 2 MiB per file, 64 MiB total source, 25,000 nodes, 100,000 relationships, 12 MiB node data, 6 MiB relationship data, and 24 MiB total graph data. Existing custom project budgets are preserved.
- Raised configurable maximums to 50,000 files, 256 MiB of source, 100,000 nodes, 1,000,000 relationships, and 64 MiB of graph JSON. Large graphs use sharded caches, with a larger view-transport budget.
- Moved the model backend, address, model name, and host Agent provider ID into persistent plugin-level configuration, so they no longer need to be entered for every project. Legacy project model configuration migrates on first use, with saved global values taking priority. Keys still use the host secret service and are not written into ordinary configuration.
- Project analysis budgets, source snapshots, notes, and architecture caches remain isolated by project. This version requires authorization for the plugin's mandatory storage capability.

## 0.1.11 — Code Atlas Branding and Release

- Standardized the plugin display name as Code Atlas. The toolbar shows the main language of analyzed source next to ATLAS, with the full language breakdown on hover. Before analysis, it shows "Code Map".
- Unified icons in blue instead of green, and aligned the tilt direction of the unpinned icon with the intended appearance.
- Rechecked analysis of the actual Runlume modules, approval, and workers areas and explicit budget truncation, adding regressions and release notes.
- Added the MIT open-source license and explanations for optional/high-risk permissions, with a signed distribution package for verification by the official plugin repository.

## 0.1.10 — Module Expansion and Configurable Analysis Budgets

- Fixed cross-file modules in file relationship graphs showing an expand button that did not work. Explicit expansion now reveals actual child files and symbols level by level; collapsing restores the prior view while preserving the original direct upstream/downstream scope.
- Expansion buttons, counts, and keyboard actions use the same candidate set. Source-analysis truncation status also appears in the maximized map.
- Increased default analysis budgets and added eight settings for file count, individual file size, total source size, node and connection counts, node and connection data sizes, and total graph data. Saved custom values are preserved, and recommended budgets can be restored.
- Budget overruns show specific reasons and an action to adjust the budget, preserving existing partial results. Repeated state updates do not repeatedly open dialogs, and ordinary parse errors are not treated as budget problems.
- Module entry points are discovered first, and structural entry points take priority over large branch bodies, reducing omissions of later modules when early directories consume the budget.
- Relationship candidates share a bounded quota, allowing unused per-file shares to be used by other files. When full, eviction is fair across files and callers. Lower-priority references cannot clear existing call categories, fixing lost actual calls in broad analyses.
- Graph caching and message transport support the new budgets. A vertical pin means pinned and a tilted pin means unpinned; unpinned-state highlighting is removed.
- Added close buttons to architecture-overview failure and cancellation notices. Old notices dismissed on the current page do not reappear on rerender, while new tasks and errors remain visible. Requests and successful caches are preserved.
- The Settings dialog keeps its heading, close button, and save button fixed. The middle content scrolls with the scrollbar hidden, and all fields remain accessible by wheel and keyboard in narrow windows.

## 0.1.7 — Source Comment Previews and Maximized Reading

- The overview shows "Configure Model" when required configuration is missing and hides it when complete. The corresponding field in Settings is consistently named "Model Backend".
- Removed the key-name input. Atlas uses the default name declared by the plugin internally; users only need to set or update the key. Empty names in older configuration remain compatible.
- Nodes with source comments show a one-line comment summary and a scrollable read-only preview on hover or keyboard focus. Nodes without comments keep their original card height.
- In addition to formal documentation comments, Rust can extract ordinary comments clearly adjacent to declarations and standalone file-header descriptions, avoiding attribution of function-body comments, strings, or trailing comments from a previous item to the next node.
- Comment summaries and previews come only from source comments and remain separate from reading notes, AI explanations, and structural summaries. Full long comments are available through the source view.
- In the maximized canvas, a single click selects a node; double-clicking, or focusing it and pressing Enter, opens a details dialog with the original reading sidebar's source, explanations, and notes.
- The details dialog reuses the original reading sidebar. Closing it keeps the canvas maximized; leaving maximized mode restores the sidebar, active tab, and unsaved note. Controls remain scrollable in narrow windows.
- The overview's empty-state description stays on one line. The source "Wrap" button now has the tooltip "Toggle automatic line wrapping in the source preview", and the relationship-scope switch is shortened to "External Users".

## 0.1.6 — File Node Origins and Long Streaming Response Fixes

- File nodes directly show their actual package name, version, and relative directory, distinguishing identically named files across packages or within different directories in one package. Long paths retain their trailing portion, with full information available in tooltips and accessible descriptions.

- Fixed valid long responses being interrupted when accumulated protocol wrappers, reasoning chunks, and completion events exceeded 2 MiB. Total SSE transfer and actual explanation text are now measured separately.
- The streaming transfer limit is 32 MiB. Individual SSE events and non-streaming JSON are each limited to 2 MiB, while actual model text remains limited to 512 KiB. Error messages identify the specific boundary reached.
- Buffers for unfinished long lines and multiline events are limited before parsing, supporting CR, LF, CRLF, and UTF-8 across read chunks. Timeout, cancellation, and completion-marker checks remain in place, and model requests are not retried automatically.
- Architecture-generation acknowledgements are bound to the source snapshot at request time. Old success replies are discarded after a snapshot change so an earlier task cannot overwrite the current diagram's state.
- Streaming overview updates preserve keyboard focus on cancellation controls, modules, and source evidence, as well as scroll and expansion state. Task completion or project switching does not move focus to unrelated controls.

## 0.1.5 — Project Architecture Overview and Streaming Reading

- Added an AI architecture diagram for the current project to the main overview, summarizing module responsibilities and key dependencies while retaining source evidence and analyzed coverage.
- Architecture diagrams use Atlas's own compatible API. Missing configuration can be completed directly for the tool AI, while the IDE Agent selection for nodes remains independent.
- Successful architecture diagrams are cached in the current project's .atlas and read first when reopening. Refresh, cancellation, or failure preserves the last successful result. Source or model configuration changes prompt an update.
- Compatible API explanations display a Markdown preview incrementally. On completion, it is replaced by the formal record. Cancellation or failure keeps unfinished text on the current page, and late chunks do not overwrite terminal state.
- Completed explanations can be added as independent note drafts, then edited and saved. Original source versions and references are preserved, without overwriting handwritten notes or automatically rebinding historical records to current source.
- Added "Show External Users" to file, directory, and package relationship graphs, controlling project callers or references outside the current scope. Downstream dependencies and nodes that also belong downstream remain visible.
- The primary network authorization entry is now "Notification Center", where an Atlas notification lets the user authorize and continue. Notifications can be resent, and the manual native command remains a fallback.
- Kept arrowheads at their original size and fixed lines extending past their tips. Connections with small vertical differences, long spans, or obstacle avoidance use smooth curves. Clicking a connection still highlights both endpoint nodes.

## 0.1.4 — Explicit Source Navigation and Centered Arrow Connections

- Map nodes and left-side source navigation now consistently use a single click to select and preview within Atlas. Double-click, Enter, expansion, and dragging no longer automatically open editors or directories.
- Source navigation is consolidated in the node context menu's "Go to Source" action, removing the duplicate source-panel entry. The menu uses only the right-clicked node, without borrowing the previous selection.
- Node menus support Mac Ctrl+click, the keyboard context menu, Escape, and viewport boundary handling. Closing a menu does not also exit maximized canvas mode.
- Menus are bound to the current project and source snapshot. Old menus become invalid after source changes, and external or unlocatable nodes stay disabled.
- Retained original arrowhead sizes, adjusting only how the final line segment joins the arrow's center axis. Tips and node edges use consistent anchors for reverse directions, same-row obstacle avoidance, short gaps, and self-loops.
- Pending network authorization now resumes through a visible native IDE command. Cards can open action search; notifications serve only as an additional entry in the current window. "Notification submitted" is no longer treated as "Dialog displayed".
- If opening authorization, Notification Center, or the permissions page fails, the pending request and manual action remain available. The web page does not approve permissions for the user or automatically run the native resume command.

## 0.1.3 — Current-Scope Analysis, Canvas Reading, and API Authorization

- Standardized context-menu actions as "Atlas: Analyze Current", supporting Rust files, directories, and Cargo packages in the project tree, as well as source editors and file tabs.
- Fixed graph budgets crowding out the target file in large projects, leaving a file node without its structure or call connections. The selected source scope and its relationships take priority, followed by dependency edges.
- File analysis retains actual package, target, and module context. Directories and packages show direct upstream/downstream relationships within their path scope. Empty scopes and limit overruns produce explicit notices instead of silently returning to the full graph.
- File-command failures appear inside Atlas and can recover even on first open. Late state and acknowledgements do not overwrite subsequent reading selections.
- The canvas can be maximized inside Atlas, with an explicit exit button and Escape to restore it. "Fit Map" remains a separate action.
- The reading sidebar uses a pin button. When unpinned, clicking a node opens it and clicking empty canvas space closes it; when pinned, it stays open. Collapsing does not lose width, current selection, or note drafts.
- Node types use consistent, restrained colors for map type text/markers and source navigation, while selection continues to use the host theme.
- Fixed source text showing through the line-number column during horizontal scrolling and selected-line backgrounds not filling the row, with support for wrapping and light/dark themes.
- Compatible APIs accept base addresses and preserve custom path prefixes. Complete Chat Completions / Responses addresses continue to use their original protocols.
- Missing domain permission shows a waiting-for-authorization state. After the user confirms through a native host notification, the same request continues. Cancellation, configuration/source changes, and redirect failures after sending do not automatically replay the request.

## 0.1.1 — File Analysis Action Loading Fix

- Fixed old map scripts remaining loaded after a local linked-plugin update, causing "Atlas: Analyze This File" to select only the node while still showing the entire-project map.
- Updated plugin and build versions so the host switches page and resource addresses and correctly enables the selected file's upstream / current file / downstream relationship view.
- Added version-update guidance for local linked-plugin delivery to prevent mixing a new backend with an old page.

## 0.1.0 — Initial Atlas V1 Implementation

- Added Rust project overviews and structural maps, with symbol search, relationship filters, local focus, zoom/pan, pinning/hiding nodes, and reading paths.
- Added source previews, editor navigation, and relationship queries through available language services, distinguishing source facts, syntax candidates, and uncovered areas.
- Third-party dependencies are collapsed by default. On-demand reading of library source is supported within authorized scope, based on parsed package identities.
- Added node notes tied to source versions, text revisions, explicit version migration, and import/export of complete reading results.
- Added reading summaries for development and maintenance, preserving questions, paths, candidate changes, constraints, verification clues, and unresolved items.
- Added host Agent task handoff, MCP context/draft writeback, and streaming through compatible APIs explicitly configured by the user.
- Current project configuration, reading results, and caches are stored together in .atlas/ at the project root. Model keys are managed by the host secret service.
- Added Chinese comments, error recovery, and capacity limits for important data and asynchronous flows.
- Adjusted Mac trackpad controls: two-finger scrolling pans, pinching zooms, and duplicate WebKit gesture events are handled.
- Switched to compact hierarchical layouts and an external-dependency grid, with a "Show All Connections" option. The first layout upgrade fits the canvas while preserving reading paths.
- Added project and source-snapshot verification, isolation of AI timers across projects, and saving-state synchronization after failure.
- Added node dragging and "Format" to restore automatic layout. Manual positions are saved with the view and remain compatible with older data.
- Single-clicking a workspace source node automatically navigates to the editor file/function. Dragging and expansion do not trigger accidental navigation.
- Integrated native host standalone tool windows and return-to-dock commands. Requires ide.commands permission and a host build supporting the corresponding actions.

- Fixed external dependency origins: removed false containment edges from the project root to all dependencies, retaining actual source users, manifest declarations, and package-to-package lockfile dependencies.
- Draws directed call relationships between visible functions/methods by default. Improved relationship quotas for large projects to retain evidence from later files and different relationship types.
- Redesigned left-side source navigation into project-source and third-party-dependency sections, describing nodes with type icons, paths, and versions.
- Clicking a connection highlights both related nodes and the relationship direction. Control sizes, spacing, and icons are consistent, and legends and statistics no longer cover the canvas.
- Both sidebars can be resized by dragging within minimum/maximum bounds. Widths are saved with the project view, and narrow windows do not overwrite desktop preferences.
- Fixed light text on light backgrounds when hovering over primary buttons, with support for host light/dark themes and narrow windows.

- Standardized sizes and states of action rows for buttons, inputs, selects, and checkboxes. Removed decorative tab frames/heavy underlines and colored stripes from notices and lists.

- IDE Agent buttons use "Explain in IDE Agent", while compatible API buttons use "AI Explanation". Improved read-only refresh for stale source and compatibility messages when standalone windows are unsupported.
- IDE Agent results support MCP, a dedicated result file in the current project, and manual receipt, distinguishing task handoff from a received result. Fixed receipt state after partially written results, scheduling failures, source-refresh failures, and idle-instance recycling.
- Compatible APIs support both Chat Completions and Responses, selecting request bodies and stream parsing by address, with handling for single JSON responses, errors, refusals, and truncation.

- AI explanation text is shown as a Markdown preview by default, supporting headings, lists, code, quotations, and tables. Long code and wide tables scroll locally. Existing results and host light/dark themes remain supported, and web links open through public host capabilities.

- Added "Atlas: Analyze This File" to project-tree and editor-file-tab context menus, opening the right-clicked target in an upstream / current file / downstream relationship view. Preserves actual relationship projections after collapse, original evidence, and origins, with first-open recovery, direction changes, return navigation, and view saving.

- Reduced toolbar and sidebar whitespace and combined node actions with the bottom zoom bar. Statistics and the legend prefer a shared row. The reading sidebar shows source directly by default, with full origin details and repeated signatures/documentation expandable on demand. Versions and error notices remain visible.

### Known Limitations

- The first version supports Rust. Teaching courses, complete project-evolution analysis, and replay of actual runtime data are left for later.
- Static candidate relationships are not equivalent to dynamic call resolution. Coverage of macros, conditional compilation, and external-library semantics is limited by the current analysis and host capabilities.
- Host Agent handoff creates a task waiting to be sent; it must be sent in the host. Atlas does not directly control the host Agent's execution or cancellation.
- Payments, commercial licensing, activation, and encryption are outside the scope of this version.
- The released source of OpenIDEA 0.1.59 does not yet include native standalone tool window actions. Older hosts report the action as unsupported; the plugin does not substitute an internal floating window.
