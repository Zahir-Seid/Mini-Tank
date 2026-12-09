use uuid::Uuid;

/// One matchmaking seat waiting to be claimed by its player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reservation {
    pub player_id: Uuid,
    pub ticks_remaining: u32,
}

/// Result of advancing the reservation timer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReservationTick {
    /// No reservation is pending.
    Idle,
    /// At least one reservation is still waiting.
    Pending,
    /// Every reservation timed out without being claimed.
    Expired(Vec<Uuid>),
}

/// Seats reserved by matchmaking. A seat is claimed when that player sends
/// `join_room`; unclaimed seats become bots after the timeout.
#[derive(Debug, Clone, Default)]
pub struct Reservations {
    entries: Vec<Reservation>,
}

impl Reservations {
    pub fn new(players: &[Uuid], timeout_ticks: u32) -> Self {
        Self {
            entries: players
                .iter()
                .map(|player_id| Reservation {
                    player_id: *player_id,
                    ticks_remaining: timeout_ticks,
                })
                .collect(),
        }
    }

    /// Seats still waiting for their human to claim them.
    pub fn pending(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub fn contains(&self, player_id: Uuid) -> bool {
        self.entries
            .iter()
            .any(|reservation| reservation.player_id == player_id)
    }

    /// Claim a reserved seat. Returns false when the player had no reservation.
    pub fn claim(&mut self, player_id: Uuid) -> bool {
        if let Some(index) = self
            .entries
            .iter()
            .position(|reservation| reservation.player_id == player_id)
        {
            self.entries.remove(index);
            true
        } else {
            false
        }
    }

    pub fn tick(&mut self) -> ReservationTick {
        if self.entries.is_empty() {
            return ReservationTick::Idle;
        }
        for reservation in &mut self.entries {
            reservation.ticks_remaining = reservation.ticks_remaining.saturating_sub(1);
        }
        if self
            .entries
            .iter()
            .all(|reservation| reservation.ticks_remaining == 0)
        {
            let expired = self
                .entries
                .drain(..)
                .map(|reservation| reservation.player_id)
                .collect();
            ReservationTick::Expired(expired)
        } else {
            ReservationTick::Pending
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claim_removes_only_that_reservation() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let mut reservations = Reservations::new(&[a, b], 3);

        assert!(reservations.contains(a));
        assert!(reservations.claim(a));
        assert!(!reservations.claim(a));
        assert_eq!(reservations.len(), 1);
        assert!(reservations.contains(b));
    }

    #[test]
    fn unclaimed_reservations_expire_together() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        let mut reservations = Reservations::new(&[a, b], 2);

        assert_eq!(reservations.tick(), ReservationTick::Pending);
        assert_eq!(reservations.tick(), ReservationTick::Expired(vec![a, b]));
        assert!(reservations.is_empty());
        assert_eq!(reservations.tick(), ReservationTick::Idle);
    }
}
