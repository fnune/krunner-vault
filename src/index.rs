use crate::backend::Item;

#[derive(Debug, Clone)]
pub struct Entry {
    pub item: Item,
    name: String,
    user: String,
    folder: String,
    hosts: Vec<String>,
}

impl Entry {
    pub fn new(item: Item) -> Self {
        Entry {
            name: item.name.to_lowercase(),
            user: item.user.as_deref().unwrap_or_default().to_lowercase(),
            folder: item.folder.as_deref().unwrap_or_default().to_lowercase(),
            hosts: item.uris.iter().filter_map(|u| host(u)).collect(),
            item,
        }
    }

    pub fn website(&self) -> Option<String> {
        self.item.uris.iter().find_map(|u| website(u))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub index: usize,
    pub score: f64,
}

pub fn host(uri: &str) -> Option<String> {
    let uri = uri.trim();
    let rest = match uri.split_once("://") {
        Some((scheme, rest))
            if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") =>
        {
            rest
        }
        Some(_) => return None,
        None => uri,
    };
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = authority.split(':').next()?.trim().to_lowercase();
    let valid = !host.is_empty()
        && host.contains('.')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    valid.then_some(host)
}

pub fn website(uri: &str) -> Option<String> {
    let uri = uri.trim();
    match uri.split_once("://") {
        Some((scheme, _))
            if scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http") =>
        {
            Some(uri.to_string())
        }
        Some(_) => None,
        None => host(uri).map(|h| format!("https://{h}")),
    }
}

fn score_name(name: &str, term: &str) -> Option<f64> {
    if name.starts_with(term) {
        return Some(1.0);
    }
    let position = name.find(term)?;
    let at_word_start = !name[..position]
        .chars()
        .next_back()
        .is_some_and(char::is_alphanumeric);
    Some(if at_word_start { 0.9 } else { 0.75 })
}

fn score_term(entry: &Entry, term: &str) -> Option<f64> {
    score_name(&entry.name, term)
        .or_else(|| entry.user.contains(term).then_some(0.6))
        .or_else(|| entry.hosts.iter().any(|h| h.contains(term)).then_some(0.55))
        .or_else(|| entry.folder.contains(term).then_some(0.45))
}

pub fn search(entries: &[Entry], query: &str, limit: usize) -> Vec<Hit> {
    let terms: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if terms.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<Hit> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            let total = terms
                .iter()
                .map(|t| score_term(entry, t))
                .sum::<Option<f64>>()?;
            Some(Hit {
                index,
                score: total / terms.len() as f64,
            })
        })
        .collect();
    hits.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| {
                entries[a.index]
                    .item
                    .name
                    .len()
                    .cmp(&entries[b.index].item.name.len())
            })
            .then_with(|| entries[a.index].name.cmp(&entries[b.index].name))
    });
    hits.truncate(limit);
    hits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::Kind;

    fn entry(name: &str, user: Option<&str>, folder: Option<&str>, uris: &[&str]) -> Entry {
        Entry::new(Item {
            id: name.to_lowercase(),
            name: name.into(),
            user: user.map(Into::into),
            folder: folder.map(Into::into),
            kind: Kind::Login,
            uris: uris.iter().map(|u| u.to_string()).collect(),
        })
    }

    fn names(entries: &[Entry], query: &str) -> Vec<String> {
        search(entries, query, 10)
            .into_iter()
            .map(|h| entries[h.index].item.name.clone())
            .collect()
    }

    #[test]
    fn every_term_must_match_somewhere() {
        let entries = vec![
            entry(
                "Bank",
                Some("me"),
                Some("Finance"),
                &["https://bank.example.ie"],
            ),
            entry("Bandcamp", None, None, &[]),
        ];
        assert_eq!(names(&entries, "ban finance"), vec!["Bank"]);
        assert_eq!(names(&entries, "ban"), vec!["Bank", "Bandcamp"]);
        assert!(names(&entries, "ban nothing").is_empty());
    }

    #[test]
    fn name_prefix_ranks_above_name_infix_and_username() {
        let entries = vec![
            entry("My GitHub", None, None, &[]),
            entry("Forge", Some("github-bot"), None, &[]),
            entry("GitHub", None, None, &[]),
        ];
        assert_eq!(names(&entries, "git"), vec!["GitHub", "My GitHub", "Forge"]);
    }

    #[test]
    fn matches_hosts_but_not_schemes_or_paths() {
        let entries = vec![entry(
            "Mail",
            None,
            None,
            &["https://app.mailbox.org/login?x=https"],
        )];
        assert_eq!(names(&entries, "mailbox.org"), vec!["Mail"]);
        assert!(names(&entries, "login").is_empty());
        assert!(names(&entries, "https").is_empty());
    }

    #[test]
    fn empty_query_matches_nothing() {
        assert!(search(&[entry("A", None, None, &[])], "  ", 10).is_empty());
    }

    #[test]
    fn host_and_website_ignore_app_uris() {
        assert_eq!(host("androidapp://com.example"), None);
        assert_eq!(
            host("https://user@Example.com:8443/path"),
            Some("example.com".into())
        );
        assert_eq!(host("example.com"), Some("example.com".into()));
        assert_eq!(website("example.com"), Some("https://example.com".into()));
        assert_eq!(website("androidapp://com.example"), None);
        assert_eq!(
            website("https://a.example/x"),
            Some("https://a.example/x".into())
        );
    }
}
