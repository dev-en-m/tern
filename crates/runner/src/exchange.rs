use std::cell::RefCell;
use std::rc::Rc;
use std::time::SystemTime;

use engine::{EngineError, Response, Sent};

pub const BODY_LIMIT: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Request,
    Before,
    After,
}

#[derive(Debug, Clone)]
pub struct Exchange {
    pub time: SystemTime,
    pub source: Source,
    pub sent: Sent,
    pub result: Result<Response, String>,
}

pub(crate) type Log = Rc<RefCell<Vec<Exchange>>>;

fn cut(body: &mut Vec<u8>) {
    body.truncate(BODY_LIMIT);
    body.shrink_to_fit();
}

impl Exchange {
    pub(crate) fn new(
        time: SystemTime,
        mut sent: Sent,
        result: &Result<Response, EngineError>,
    ) -> Self {
        cut(&mut sent.body);
        let mut result = result.as_ref().cloned().map_err(ToString::to_string);
        if let Ok(response) = &mut result {
            cut(&mut response.body);
        }
        Self {
            time,
            source: Source::Request,
            sent,
            result,
        }
    }
}
