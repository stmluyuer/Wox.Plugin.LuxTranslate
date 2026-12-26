mod batch;
mod dispatch;
mod query;
mod timers;

use crate::{domain::*, ui::*, App};
use wox_plugin::*;

pub use batch::Batches;
pub use dispatch::{Destination, Pending, Single, Work};
pub use query::Capture;
pub use timers::Timers;

#[derive(Clone)]
pub(crate) struct Plan {
    input: Input,
    sources: Vec<Source>,
    drafts: Vec<Edition>,
    display: String,
    pid: i64,
    start: bool,
    lane: Option<String>,
    silent: bool,
}

impl App {
    fn discard_work(&mut self, c: &Context, keep: impl Fn(&Work) -> bool) {
        self.queue.retain(&keep);
        let obsolete: Vec<_> =
            self.pending.iter().filter(|(_, p)| !keep(&p.work)).map(|(key, _)| key.clone()).collect();
        for key in obsolete {
            // 先撤掉本地所有权，再通知 Core，取消回调不能将旧行改成「网络错误」。
            if let Some(pending) = self.pending.remove(&key) {
                pending.cancel(c);
            }
        }
    }

    fn unbind(&mut self, c: &Context) {
        self.confirmed = None;
        self.epoch = self.epoch.wrapping_add(1);
        // 后台截图可以继续发请求，但离开后不能再改写旧结果页。
        if let Some(batch) = &mut self.batches.shot {
            batch.rows.clear();
        }
        self.stop_page_timers(c);
        self.rows.clear();
        let shot = self.shot_id();
        self.discard_work(c, |work| work.detached && shot.as_deref().is_some_and(|id| work.belongs_to(id)));
        if let Some(batch) = self.batches.foreground.take() {
            batch.leave(&mut self.book);
        }
    }

    pub fn cancel_shot(&mut self, c: &Context) {
        if let Some(batch) = self.batches.shot.take() {
            self.discard_work(c, |w| !w.belongs_to(&batch.doc.id));
        }
    }

    pub fn cancel_all(&mut self, c: &Context) {
        self.confirmed = None;
        self.candidates.clear();
        self.batches = Batches::default();
        self.discard_work(c, |_| false);
        self.capture = None;
    }

    pub fn shot_id(&self) -> Option<String> {
        self.batches.shot.as_ref().map(|b| b.doc.id.clone())
    }

    pub fn leave(&mut self, c: &Context) {
        self.unbind(c);
        self.catalog.leave_filters();
        self.capture = None;
        self.typing_ocr = false;
        self.query = Query::default();
        if !self.settings.remember && self.book.attachment.is_none() {
            self.book.current = None;
        }
        self.prune_candidates();
    }

    pub fn unload(&mut self, c: &Context) {
        self.cancel_all(c);
        self.stop_page_timers(c);
        self.stop_voice(c);
        self.book.cancel_capture();
        self.rows.clear();
    }
}
