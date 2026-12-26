use super::*;

const INPUT: &str = "lux.input";
const IDLE: &str = "lux.idle";
const PAINT: &str = "lux.paint";

#[derive(Default)]
pub struct Timers {
    input_row: Option<String>,
    ready: bool,
    idle_at: Option<u64>,
    paint_at: Option<u64>,
}

impl Timers {
    pub(super) fn input_ready(&self) -> bool {
        self.ready
    }
}

// 定时器只带随机标识，不把原文、网址或用户配置交给调度器。
fn arm(c: &Context, option: CreateAlarmOption) -> bool {
    WoxApi.create_alarm(c, option.persist_across_sessions(false)).success
}

fn clear(c: &Context, name: &str) {
    WoxApi.clear_alarm(c, ClearAlarmOption::new(name));
}

// RefreshQuery 没有 expectedQueryId。先核对随机行仍在，再由新查询核对正文、选区和筛选。
fn visible_row(c: &Context, id: &str) -> bool {
    WoxApi.is_visible(c)
        && wox_plugin::abi::call_wox_api::<_, serde_json::Value>(
            "GetUpdatableResult",
            &serde_json::json!({"resultId": id}),
        )
        .is_ok_and(|row| row.is_object())
}

fn refresh(c: &Context) {
    WoxApi.refresh_query(c, RefreshQueryParam::default().preserve_selected_index(true));
}

impl App {
    pub(super) fn defer_typing(&mut self, c: &Context, filters: Vec<QueryRefinement>) -> QueryResponse {
        let zh = self.settings.zh;
        let mut row = Row::new(tr(zh, "等待输入完成…", "Waiting for input…"), "")
            .actions(vec![Action::new(tr(zh, "立即翻译", "Translate now"), |app, c, _| {
                if app.timers.input_row.take().is_some() {
                    clear(c, INPUT);
                }
                app.timers.ready = true;
                refresh(c);
                Ok(())
            })]);
        if arm(c, CreateAlarmOption::after(INPUT, 270).with_data(&row.id)) {
            self.timers.input_row = Some(row.id.clone());
        } else {
            // 不可用时等用户明确提交，不能把每次按键都发往在线服务。
            row.title = tr(zh, "按回车翻译", "Press Enter to translate").into();
        }
        self.reply(vec![row], 0.38, filters)
    }

    pub(super) fn stop_page_timers(&mut self, c: &Context) {
        self.timers.ready = false;
        if self.timers.input_row.take().is_some() {
            clear(c, INPUT);
        }
    }

    // 所有并发段共享最近一次到期闹钟。收包后只更新内存时间，旧闹钟触发时再按新期限安排，
    // 避免每个流式 token 都写一次宿主调度器。
    pub(crate) fn sync_idle_alarm(&mut self) {
        let Some(deadline) = self.next_deadline() else {
            if self.timers.idle_at.take().is_some() {
                clear(&self.ctx, IDLE);
            }
            if self.timers.paint_at.take().is_some() {
                clear(&self.ctx, PAINT);
            }
            return;
        };
        self.ensure_idle_alarm(deadline);
    }

    // 所有面板共用一次临时唤醒。只补画最后一个被合并的帧，不续发、不重试。
    pub(super) fn defer_frame(&mut self, at: u64) {
        if self.timers.paint_at.is_none() && arm(&self.ctx, CreateAlarmOption::at(PAINT, at as i64)) {
            self.timers.paint_at = Some(at);
        }
    }

    pub(super) fn ensure_idle_alarm(&mut self, deadline: u64) -> bool {
        if self.timers.idle_at.is_some_and(|at| at <= deadline) {
            return true;
        }
        if !arm(&self.ctx, CreateAlarmOption::at(IDLE, deadline as i64)) {
            return false;
        }
        self.timers.idle_at = Some(deadline);
        true
    }

    pub(crate) fn alarm(&mut self, c: &Context, alarm: PluginAlarm) {
        match alarm.name.as_str() {
            INPUT if self.timers.input_row.as_ref() == Some(&alarm.data) => {
                self.timers.input_row = None;
                if visible_row(c, &alarm.data) {
                    self.timers.ready = true;
                    refresh(c);
                }
            }
            IDLE if self.timers.idle_at == Some(alarm.scheduled_at as u64) => {
                self.timers.idle_at = None;
                self.expire_idle(c);
            }
            PAINT if self.timers.paint_at == Some(alarm.scheduled_at as u64) => {
                self.timers.paint_at = None;
                self.flush_frames();
            }
            _ => {}
        }
    }
}
