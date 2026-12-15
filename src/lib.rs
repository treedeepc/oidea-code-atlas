//! Code Atlas：版本绑定的多语言源码阅读工作区。
pub mod ai;
pub mod analysis;
pub mod bridge;
pub mod language;
mod mcp;
pub mod model;
pub mod notes;
pub mod store;

use openidea_plugin::views::{View, ViewEvent, Viewport, Views};
use openidea_plugin::{Context, Error, Event, Invocation, McpProvider, Plugin, register_plugin};

#[derive(Default)]
pub struct Main {
    bridge: bridge::AtlasBridge,
}

impl Plugin for Main {
    fn activate(&mut self, context: &Context) -> Result<(), Error> {
        self.bridge.activate(context)
    }
    fn deactivate(&mut self) {
        self.bridge.deactivate();
    }
    fn run_command(
        &mut self,
        id: &str,
        ctx: &Invocation,
        arg: Option<&str>,
    ) -> Result<Option<String>, Error> {
        // Distinct manifest command IDs keep each host menu condition bounded and
        // avoid menu/command de-duplication; all aliases use existing target validation.
        let id = match id {
            "analyze-polyglot-file" | "analyze-native-file" | "analyze-extra-file" => {
                "analyze-file"
            }
            "analyze-python-package"
            | "analyze-polyglot-package"
            | "analyze-native-package"
            | "analyze-extra-package" => "analyze-current",
            "analyze-polyglot-editor" | "analyze-extra-editor" => "analyze-editor-file",
            _ => id,
        };
        self.bridge.command_with_argument(id, ctx, arg)
    }
    fn handle_events(&mut self, events: &[Event], ctx: &Invocation) {
        self.bridge.events(events, ctx);
    }
}

impl Views for Main {
    fn render(
        &mut self,
        view: &str,
        _viewport: Option<Viewport>,
        _ctx: &Invocation,
    ) -> Result<View, Error> {
        if view != bridge::VIEW_ID {
            return Err(Error::NotFound(format!("view {view}")));
        }
        // 正式网页由 manifest 的 web 字段加载；保留声明式回退，避免伪造静态演示数据。
        Ok(View::message("Code Atlas 正在加载源码阅读工作区。"))
    }
    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        if view != bridge::VIEW_ID {
            return Err(Error::NotFound(format!("view {view}")));
        }
        match event {
            ViewEvent::Message(message) => self.bridge.handle_message(&message, ctx),
            ViewEvent::Button(id) => self.bridge.command(&id, ctx).map(|_| ()),
            _ => Ok(()),
        }
    }
}

impl McpProvider for Main {
    fn call(&mut self, tool: &str, arguments: &str, ctx: &Invocation) -> Result<String, Error> {
        self.bridge.mcp(tool, arguments, ctx)
    }
}

// v0.1.59 的真实 SDK 可组合这些导出；Wasm 编译会校验所有相关 trait 约束。
register_plugin!(Main, views, mcp);
