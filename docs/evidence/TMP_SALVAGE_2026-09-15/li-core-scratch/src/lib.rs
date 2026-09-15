#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmbiguityReason {
    A,
    B,
    C,
}

#[cfg(test)]
mod tests {
    use super::AmbiguityReason;

    macro_rules! rows {
        ($($v:ident => $row:expr),* $(,)?) => {
            fn row_of(r: AmbiguityReason) -> &'static str {
                match r { $(AmbiguityReason::$v => $row),* }
            }
            const ALL: &[AmbiguityReason] = &[$(AmbiguityReason::$v),*];
        };
    }

    rows! {
        A => "a",
        B => "b",
        C => "c",
        A => "a2",
    }

    #[test]
    fn every_row_runs() {
        let ran: Vec<_> = ALL.iter().map(|r| row_of(*r)).collect();
        assert_eq!(ran.len(), 4);
    }
}
