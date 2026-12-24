/// How often the server looks for project updates. Single source for the accepted values
/// and the interval each one applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckFrequency {
    Daily,
    Every3Days,
    Weekly,
    Biweekly,
    Manual,
}

impl CheckFrequency {
    pub const ALL: [CheckFrequency; 5] = [
        CheckFrequency::Daily,
        CheckFrequency::Every3Days,
        CheckFrequency::Weekly,
        CheckFrequency::Biweekly,
        CheckFrequency::Manual,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            CheckFrequency::Daily => "daily",
            CheckFrequency::Every3Days => "3days",
            CheckFrequency::Weekly => "weekly",
            CheckFrequency::Biweekly => "biweekly",
            CheckFrequency::Manual => "manual",
        }
    }

    pub fn from_value(raw: &str) -> Option<Self> {
        let value = raw.trim().to_lowercase();
        Self::ALL.into_iter().find(|f| f.as_str() == value)
    }

    /// Days between checks, or `None` when only manual checks run.
    pub fn interval_days(&self) -> Option<i64> {
        match self {
            CheckFrequency::Daily => Some(1),
            CheckFrequency::Every3Days => Some(3),
            CheckFrequency::Weekly => Some(7),
            CheckFrequency::Biweekly => Some(14),
            CheckFrequency::Manual => None,
        }
    }
}
