use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Staff {
    pub id: u32,
    pub name: String,
    pub club_id: u32,
    pub role: String,
}
