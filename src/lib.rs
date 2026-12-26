//! LuxTranslate · Wox WASM guest. Wox serializes calls into this instance.
mod commands;
mod desk;
mod domain;
mod engine;
mod glossary;
mod host;
mod images;
mod native;
mod pages;
mod pipeline;
mod revisions;
mod runtime;
mod settings;
mod storage;
mod text;
mod ui;
mod view;

use domain::*;
use runtime::{Batches, Capture, Pending, Work};
use settings::Catalog;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use storage::Notebook;
use ui::Row;
use wox_plugin::*;

#[derive(Default)]
struct App {
    catalog: Catalog,
    book: Notebook,
    settings: Settings,
    ctx: Context,
    query: Query,
    trigger: String,
    confirmed: Option<(Box<runtime::Plan>, Vec<host::Once>)>,
    epoch: u64,
    list_offset: usize,
    rows: HashMap<String, Row>,
    pending: HashMap<String, Pending>,
    queue: VecDeque<Work>,
    timers: runtime::Timers,
    refinements: Vec<QueryRefinement>,
    // 彩云的 JWT 和到期毫秒时间戳。只在本次运行中复用，不写入设置。
    caiyun: Option<(String, u64)>,
    batches: Batches,
    candidates: VecDeque<std::rc::Rc<desk::Candidate>>,
    capture: Option<Capture>,
    typing_ocr: bool,
    speech: String,
    data_notice: String,
    platform: String,
}

// SDK 的回调独立于 WoxPlugin::query。仅保存行 ID 和代次到 SDK，不捕获正文或配置。
thread_local! {
    static DESK: RefCell<App> = RefCell::new(App::default());
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> R {
    DESK.with(|cell| {
        let mut app = cell.borrow_mut();
        let result = f(&mut app);
        // 请求也能从表单、预览事件和快捷操作启动；统一在回调退出前核对下一次唤醒。
        app.sync_idle_alarm();
        result
    })
}

#[derive(Default)]
struct LuxTranslate;

impl WoxPlugin for LuxTranslate {
    fn init(&mut self, ctx: &Context, api: &WoxApi, params: InitParams) -> PluginResult<()> {
        with_app(|app| {
            app.unload(ctx);
            *app = App { trigger: "tr".into(), platform: params.platform, ..App::default() };
            if let Err(reason) = app.book.init(ctx) {
                app.data_notice = reason;
            }
        });
        api.on_setting_changed(ctx, |_, _, key, value| {
            if key.starts_with("lux3_") {
                with_app(|app| {
                    app.catalog.invalidate();
                    // 只有关闭开关时才清空最近记录，旧截图晚到不能清掉后来打开开关后产生的新译文。
                    if key == "lux3_remember_recent" && value == "false" {
                        app.settings.remember = false;
                        app.book.recent.clear();
                        app.batches.forget_recent();
                        app.prune_candidates();
                    }
                });
            }
        });
        api.on_get_dynamic_setting(ctx, |c, _, key| {
            with_app(|app| match app.catalog.dynamic(c, &key) {
                Ok(raw) => PluginSettingDefinitionItem::from_raw(raw),
                Err(reason) => {
                    app.data_notice = reason;
                    PluginSettingDefinitionItem::empty()
                }
            })
        });
        api.on_leave_plugin_query(ctx, |c, _| with_app(|app| app.leave(c)));
        api.on_unload(ctx, |c, _| with_app(|app| app.unload(c)));
        Ok(())
    }

    fn on_alarm(&mut self, ctx: &Context, _: &WoxApi, alarm: PluginAlarm) -> PluginResult<()> {
        with_app(|app| app.alarm(ctx, alarm));
        Ok(())
    }

    fn query(&mut self, ctx: &Context, _: &WoxApi, query: Query) -> PluginResult<QueryResponse> {
        Ok(with_app(|app| match app.query(ctx, query) {
            Ok(reply) => reply,
            Err(reason) => {
                let title = tr(app.settings.zh, "未能完成操作", "Action unavailable");
                app.reply(vec![Row::new(title, &reason).body(reason.clone())], 0.0, Vec::new())
            }
        }))
    }
}

wox_plugin::export_wox_plugin!(LuxTranslate);
