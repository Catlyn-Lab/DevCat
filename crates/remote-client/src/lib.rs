//! The client side of DevCat remote access: one QUIC connection per paired computer, calls answered
//! by id, events from the computer handed to the app through a `Sink`. No Tauri code: DevCat Mobile
//! (`mobile/src-tauri`) and the desktop app's Computers (`src-tauri/src/computers.rs`) both use it.
pub mod client;
pub mod store;

/// Whether a bot's last word is only that there was nothing to tell ("Nothing new.", or the
/// `NOTHING_NEW` its instructions ask for). Nobody is notified of that. The computer decides it;
/// the phone asks too, for a computer with DevCat 0.47 or older.
pub fn nothing_new(text: &str) -> bool {
    const SAYS: &[&str] = &[
        "nothing new", "nothing is new", "there is nothing new", "nothing new to report", "nothing to report", "nothing changed", "nothing has changed", "no changes", "no change", "no news", "no new activity", "no activity", "no updates", "no update",
        "tidak ada yang baru", "tak ada yang baru", "belum ada yang baru", "tidak ada hal baru", "tidak ada perubahan", "belum ada perubahan", "tidak ada aktivitas", "tidak ada aktivitas baru", "belum ada aktivitas baru", "tidak ada kabar baru", "tidak ada pembaruan", "tidak ada update", "tidak ada update baru",
    ];
    if text.len() > 200 {
        return false;
    }
    let words: String = text.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    SAYS.contains(&words.as_str())
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_whole_nothing_new_counts() {
        for t in ["NOTHING_NEW", "Tidak ada yang baru.", "**Nothing new.**\n", "No changes"] {
            assert!(super::nothing_new(t), "{t}");
        }
        for t in ["", "Nothing new in #12, but #13 was merged", "Tidak ada yang baru di #12. #13 menunggu kamu.", "Done"] {
            assert!(!super::nothing_new(t), "{t}");
        }
    }
}
