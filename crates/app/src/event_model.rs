//! 按需取行的事件列表模型：只为当前可见行提供数据，不复制整份文档。

use mka_format::MacroDoc;
use slint::{Model, ModelNotify, ModelTracker};
use std::rc::Rc;
use std::sync::Arc;

use crate::EventRow;

pub struct EventModel {
    doc: Arc<MacroDoc>,
    notify: ModelNotify,
}

impl EventModel {
    pub fn new(doc: Arc<MacroDoc>) -> Rc<Self> {
        Rc::new(Self {
            doc,
            notify: ModelNotify::default(),
        })
    }
}

impl Model for EventModel {
    type Data = EventRow;

    fn row_count(&self) -> usize {
        self.doc.events.len()
    }

    fn row_data(&self, row: usize) -> Option<Self::Data> {
        let event = self.doc.events.get(row)?;
        Some(EventRow {
            idx: (row + 1) as i32,
            time: event.time_text().into(),
            action: event.kind.action_text().into(),
            detail: event.kind.detail_text().into(),
        })
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.notify
    }
}
