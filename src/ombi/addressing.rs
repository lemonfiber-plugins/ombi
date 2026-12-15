//! Where whoever asked for a request already hears from Ombi: nowhere of their own,
//! because Ombi reaches Pushover and Pushbullet with the household's tokens alone.

use async_trait::async_trait;
use lemonfiber_ports::media::Kind;
use lemonfiber_ports::service::{Address, Addressing, Failure};

use super::records::{filed, films, seasons};
use super::Ombi;

#[async_trait]
impl Addressing for Ombi {
    async fn reachable(&self, request: i64) -> Result<Vec<Address>, Failure> {
        let missing = || self.refused("Ombi holds no request by that number");
        let (kind, id) = filed(request).ok_or_else(missing)?;
        let held = match kind {
            Kind::Movies => films(self).await?.iter().any(|film| film.id == id),
            Kind::Tv => seasons(self).await?.iter().any(|asked| asked.id == id),
        };
        if held {
            Ok(Vec::new())
        } else {
            Err(missing())
        }
    }
}

#[cfg(test)]
mod tests;
