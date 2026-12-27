use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};

use dch_proto::newer;

/// Ritmo entre quien captura y quien confirma.
pub struct Pace {
    sent: AtomicU32,
    acked: AtomicU32,
    window: AtomicU32,
    key: AtomicBool,
    stop: AtomicBool,
}
impl Default for Pace {
    fn default() -> Self {
        Self {
            sent: 0.into(),
            acked: 0.into(),
            window: 2.into(),
            key: true.into(),
            stop: false.into(),
        }
    }
}

impl Pace {
    /// Confirma hasta `seq`. Se ignoran valores repetidos, atrasados o de fotogramas no enviados.
    pub fn ack(&self, seq: u32) -> bool {
        let ok = newer(seq, self.acked.load(SeqCst)) && !newer(seq, self.sent.load(SeqCst));
        if ok {
            self.acked.store(seq, SeqCst)
        }
        ok
    }
    pub fn request_key(&self) {
        self.key.store(true, SeqCst)
    }
    /// Fotogramas en vuelo permitidos: los que caben en una ida y vuelta, más uno, entre 2 y 12.
    pub fn set_rtt(&self, rtt: std::time::Duration, fps: u32) {
        let n = (rtt.as_secs_f64() * fps as f64).ceil() as u32 + 1;
        self.window.store(n.clamp(2, 12), SeqCst)
    }
    pub fn stop(&self) {
        self.stop.store(true, SeqCst)
    }
    pub fn stopped(&self) -> bool {
        self.stop.load(SeqCst)
    }
    pub fn ready(&self) -> bool {
        let flying = self.sent.load(SeqCst).wrapping_sub(self.acked.load(SeqCst));
        flying < self.window.load(SeqCst)
    }
    pub fn key_requested(&self) -> bool {
        self.key.load(SeqCst)
    }
    pub fn take_key(&self) -> bool {
        self.key.swap(false, SeqCst)
    }
    /// Número del fotograma que se entrega ahora.
    pub fn next_seq(&self) -> u32 {
        self.sent.fetch_add(1, SeqCst).wrapping_add(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_acumula_y_no_acepta_confirmaciones_falsas() {
        let p = Pace::default();
        assert!(p.ready());
        assert_eq!((p.next_seq(), p.next_seq()), (1, 2));
        assert!(!p.ready(), "con dos en vuelo debe esperar");
        assert!(!p.ack(3), "no se ha enviado");
        assert!(!p.ready());
        assert!(p.ack(1) && p.ready());
        assert!(!p.ack(1) && !p.ack(0));
        assert!(p.ack(2));
        p.set_rtt(std::time::Duration::from_millis(100), 60);
        for _ in 0..7 {
            assert!(p.ready());
            p.next_seq();
        }
        assert!(!p.ready());
    }
}
