//! The conversion pace this host measured, kept for the next start of the
//! server: right after a start nothing is measured yet, and a film that plays
//! then would slow the test.
use super::pace::Rates;
use crate::{
    database::{Column, Database, DbGuard, Value},
    error::Result,
};
use std::sync::Arc;

pub struct PaceStore {
    db: Arc<Database>,
    /// The processors and the ffmpeg. A figure of another host does not count:
    /// a data folder can move.
    host: String,
}

impl PaceStore {
    pub fn new(db: Arc<Database>, cpu: &str, ffmpeg_version: &str) -> PaceStore {
        PaceStore {
            db,
            host: format!("{cpu}\n{ffmpeg_version}"),
        }
    }

    /// The database can be busy for a moment, so each use makes the table that
    /// it needs, and a failure costs that use only.
    fn table(&self) -> Result<DbGuard<'_>> {
        let mut conn = self.db.lock();
        let blob = self.db.dialect().blob_type();
        conn.execute(
            &format!("CREATE TABLE IF NOT EXISTS vod_conversion_pace (chain TEXT PRIMARY KEY, measured_on TEXT NOT NULL, rates {blob} NOT NULL)"),
            &[],
        )?;
        Ok(conn)
    }

    fn measured_on(&self, question: &str) -> Value {
        Value::Text(format!("{}\n{question}", self.host))
    }

    /// The last pace of `chain` that this host measured for `question`
    /// ([`super::hw::pace_question`]). It is to be measured again.
    pub fn load(&self, chain: &str, question: &str) -> Result<Option<Rates>> {
        let d = self.db.dialect();
        let row = self.table()?.query_one(
            &format!(
                "SELECT rates FROM vod_conversion_pace WHERE chain = {} AND measured_on = {}",
                d.placeholder(1),
                d.placeholder(2)
            ),
            &[Value::Text(chain.into()), self.measured_on(question)],
            &[Column::Blob],
        )?;
        let Some([Value::Blob(json)]) = row.as_deref() else {
            return Ok(None);
        };
        // A broken entry is none.
        let rates = serde_json::from_slice::<Rates>(json).ok();
        let rates = rates.filter(|r| {
            let sum = r.source + r.picture;
            r.source >= 0.0 && r.picture >= 0.0 && sum > 0.0 && sum.is_finite()
        });
        Ok(rates.map(|rates| Rates {
            provisional: true,
            ..rates
        }))
    }

    /// Replaces what is stored for `chain`. Only for a pace that had the
    /// machine to itself.
    pub fn save(&self, chain: &str, question: &str, rates: &Rates) -> Result<()> {
        let d = self.db.dialect();
        let json = serde_json::to_vec(rates).expect("two numbers and a flag");
        self.table()?.execute(
            &format!(
                "INSERT INTO vod_conversion_pace (chain, measured_on, rates) VALUES ({}, {}, {}) ON CONFLICT (chain) DO UPDATE SET measured_on = excluded.measured_on, rates = excluded.rates",
                d.placeholder(1),
                d.placeholder(2),
                d.placeholder(3)
            ),
            &[
                Value::Text(chain.into()),
                self.measured_on(question),
                Value::Blob(json),
            ],
        )?;
        Ok(())
    }
}
