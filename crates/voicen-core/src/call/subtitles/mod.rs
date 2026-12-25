//! Live subtitles of a call (spec 008, contracts/core-subtitles.md). The port the call writer
//! feeds is [`crate::call::session::SubtitleConsumer`]; [`feed`] is the bounded adapter behind it
//! that hands the writer's events to another thread without ever making the writer wait.

pub mod board;
pub mod cutter;
pub mod feed;

pub use cutter::{
    CutOutput, Phrase, PhraseCutter, PHRASE_MAX_MS, PHRASE_PAUSE_MS, STEP_MS, WINDOW_MS,
};
pub use feed::{feed_channel, FeedItem, FeedReceiver, FeedSender};
