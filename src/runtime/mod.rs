mod batch;
mod dispatch;
mod query;
mod timers;

use crate::{domain::*, ui::*, App};
use wox_plugin::*;

pub use batch::Batch;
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
        // 先解绑前一页。续译等待期间离开时只保存进度，不能再改写或唤回旧结果页。
        if let Some(batch) = &mut self.batch {
            batch.rows.clear();
        }
        self.stop_page_timers(c);
        self.rows.clear();
        let shot = self.shot_id();
        self.discard_work(c, |work| work.detached && shot.as_deref().is_some_and(|id| work.belongs_to(id)));
        if let Some(batch) = self.batch.as_mut() {
            if !batch.shot {
                batch.doc.running_sources = 0;
                self.book.update(&batch.doc);
                self.batch = None;
            }
        }
    }

    pub fn cancel_batch(&mut self, c: &Context) {
        if let Some(batch) = self.batch.take() {
            self.discard_work(c, |w| !w.belongs_to(&batch.doc.id));
        }
    }

    pub fn cancel_all(&mut self, c: &Context) {
        self.confirmed = None;
        self.candidates.clear();
        self.batch = None;
        self.discard_work(c, |_| false);
        self.capture = None;
    }

    pub fn shot_id(&self) -> Option<String> {
        self.batch.as_ref().filter(|b| b.shot).map(|b| b.doc.id.clone())
    }

    pub fn leave(&mut self, c: &Context) {
        self.unbind(c);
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
