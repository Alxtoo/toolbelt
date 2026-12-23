//! FL-3: what the flyout's search bar finds beside the clips: snippets and notes.

use crate::modules::{clipboard, scratch};
use crate::{AppState, Db};
use serde::Serialize;
use tauri::{AppHandle, Manager};

const MIN_CHARS: usize = 2;
const MAX: usize = 3; // of each

#[derive(Serialize)]
pub struct Snippet {
    id: i64,
    name: String,
    /// Its start, at most 80 characters.
    preview: String,
}

#[derive(Serialize, Default)]
pub struct Found {
    snippets: Vec<Snippet>,
    notes: Vec<scratch::Found>,
}

/// None: too short to search for (nothing leaves the database).
fn searched(query: &str) -> Option<&str> {
    Some(query.trim()).filter(|q| q.chars().count() >= MIN_CHARS)
}

/// The snippets and notes holding `query`. Read-only; the lock is never held for all of it.
#[tauri::command]
pub async fn flyout_search(app: AppHandle, query: String) -> Result<Found, String> {
    if searched(&query).is_none() {
        return Ok(Found::default());
    }
    clipboard::off_ui(move || {
        let Some(q) = searched(&query) else { return Ok(Found::default()) };
        let with_notes = app.state::<AppState>().config.lock().unwrap().enabled("scratch");
        let snippets = clipboard::snippets::search(&app.state::<Db>().0.lock().unwrap(), &app.state::<clipboard::Keys>(), q, MAX).map_err(|e| e.to_string())?;
        let notes = if with_notes { scratch::search(&app.state::<Db>().0, q, MAX).map_err(|e| e.to_string())? } else { Vec::new() };
        let short = |s: clipboard::snippets::Snippet| Snippet { id: s.id, name: s.name, preview: scratch::excerpt_start(&s.preview, 79) };
        Ok(Found { snippets: snippets.into_iter().map(short).collect(), notes })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_characters_at_least() {
        for q in ["", " ", "a", " é  "] {
            assert_eq!(searched(q), None);
        }
        assert_eq!(searched(" éa "), Some("éa"));
    }
}
