//! Atom feed generation for blog posts.
//!
//! Generates a valid Atom 1.0 feed (feed.xml) from blog posts,
//! equivalent to the `jekyll-feed` plugin output.

use std::fs;
use std::path::Path;

use serde_yaml::Value;

use crate::collection::{extract_categories, extract_tags, CollectionItem};
use crate::config::SiteConfig;
use crate::template::filters::strip_html_jekyll;

/// Maximum number of posts to include in the feed.
/// Jekyll's `jekyll-feed` plugin defaults to 10.
const DEFAULT_MAX_POSTS: usize = 10;

/// Errors that can occur during feed generation.
#[derive(Debug, thiserror::Error)]
pub enum FeedError {
    #[error("I/O error writing feed to {path}: {source}")]
    WriteFile {
        path: String,
        source: std::io::Error,
    },
}

/// Options for feed generation.
#[derive(Debug, Clone)]
pub struct FeedOptions {
    /// Maximum number of posts to include.
    pub max_posts: usize,
}

impl Default for FeedOptions {
    fn default() -> Self {
        Self {
            max_posts: DEFAULT_MAX_POSTS,
        }
    }
}

/// Generate Atom feed XML from a list of blog posts and site configuration.
///
/// Posts are sorted by date descending (newest first) and limited to
/// `options.max_posts`. Posts without a date are excluded.
///
/// Returns the Atom XML as a string.
pub fn generate_atom_feed(
    posts: &[CollectionItem],
    config: &SiteConfig,
    options: &FeedOptions,
) -> String {
    generate_atom_feed_at(posts, config, options, &crate::build_time::BuildTime::now())
}

/// Generate Atom feed XML using the build's single frozen clock instant.
pub fn generate_atom_feed_at(
    posts: &[CollectionItem],
    config: &SiteConfig,
    options: &FeedOptions,
    build_time: &crate::build_time::BuildTime,
) -> String {
    generate_atom_feed_with_authors(posts, config, options, build_time, None)
}

fn generate_atom_feed_with_authors(
    posts: &[CollectionItem],
    config: &SiteConfig,
    options: &FeedOptions,
    build_time: &crate::build_time::BuildTime,
    authors: Option<&Value>,
) -> String {
    // Filter posts with dates and sort by date descending
    let mut dated_posts: Vec<&CollectionItem> = posts.iter().filter(|p| p.date.is_some()).collect();
    dated_posts.sort_by(|a, b| {
        let da = crate::collection::date_sort_key(a.date.as_deref().unwrap_or(""));
        let db = crate::collection::date_sort_key(b.date.as_deref().unwrap_or(""));
        db.cmp(&da).then_with(|| b.slug.cmp(&a.slug))
    });
    dated_posts.truncate(options.max_posts);

    // Determine the feed updated time: use the most recent post date, or fallback to now
    let updated = dated_posts
        .first()
        .and_then(|p| p.date.as_deref())
        .map(format_date_to_rfc3339)
        .unwrap_or_else(|| {
            build_time
                .utc()
                .format("%Y-%m-%dT%H:%M:%S+00:00")
                .to_string()
        });

    let site_url = &config.url;
    let site_title = xml_escape(&config.title);
    let feed_url = format!("{site_url}/feed.xml");

    let mut xml = String::with_capacity(8192);
    xml.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    xml.push_str("<feed xmlns=\"http://www.w3.org/2005/Atom\">\n");
    xml.push_str(
        "  <generator uri=\"https://github.com/rustkyll/rustkyll\">rustkyll</generator>\n",
    );
    xml.push_str(&format!(
        "  <link href=\"{feed_url}\" rel=\"self\" type=\"application/atom+xml\"/>\n"
    ));
    xml.push_str(&format!(
        "  <link href=\"{site_url}/\" rel=\"alternate\" type=\"text/html\"/>\n"
    ));
    xml.push_str(&format!("  <updated>{updated}</updated>\n"));
    xml.push_str(&format!("  <id>{site_url}/feed.xml</id>\n"));
    xml.push_str(&format!("  <title type=\"html\">{site_title}</title>\n"));

    // D19: Emit <subtitle> if site has a description configured
    // jekyll-feed uses site.description for this element
    let description = get_site_description(config);
    if let Some(desc) = &description {
        if !desc.is_empty() {
            xml.push_str(&format!("  <subtitle>{}</subtitle>\n", xml_escape(desc)));
        }
    }

    for post in &dated_posts {
        write_entry(&mut xml, post, config, authors);
    }

    xml.push_str("</feed>\n");
    xml
}

/// Get the site description from config.
///
/// Checks `config.extras` for "description", "tagline", or "subtitle" keys,
/// matching how jekyll-feed finds the subtitle.
fn get_site_description(config: &SiteConfig) -> Option<String> {
    for key in &["description", "tagline", "subtitle"] {
        if let Some(val) = config.extras.get(*key) {
            if let Some(s) = val.as_str() {
                if !s.is_empty() {
                    return Some(s.to_string());
                }
            }
        }
    }
    None
}

/// Write a single Atom entry for a blog post.
fn write_entry(
    xml: &mut String,
    post: &CollectionItem,
    config: &SiteConfig,
    authors: Option<&Value>,
) {
    let site_url = &config.url;
    let post_url = format!("{site_url}{}", post.url);
    let date = post.date.as_deref().unwrap_or("");
    let published = format_date_to_rfc3339(date);

    // D22: Entry <id> uses URL without .html extension, matching jekyll-feed format
    let entry_id = format!("{site_url}{}", post.url.trim_end_matches(".html"));

    // Title from front matter, fallback to slug
    let title = post
        .front_matter
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or(&post.slug);
    let title_escaped = xml_escape(title);

    xml.push_str("  <entry>\n");
    xml.push_str(&format!(
        "    <title type=\"html\">{title_escaped}</title>\n"
    ));
    xml.push_str(&format!(
        "    <link href=\"{post_url}\" rel=\"alternate\" type=\"text/html\" title=\"{title_escaped}\"/>\n"
    ));
    xml.push_str(&format!("    <published>{published}</published>\n"));
    xml.push_str(&format!("    <updated>{published}</updated>\n"));
    xml.push_str(&format!("    <id>{entry_id}</id>\n"));

    // D20: Content uses CDATA wrapping with xml:base attribute, matching jekyll-feed
    let content = if !post.html_content.is_empty() {
        Some(&post.html_content)
    } else {
        None
    };

    if let Some(html) = content {
        xml.push_str(&format!(
            "    <content type=\"html\" xml:base=\"{post_url}\"><![CDATA[{html}]]></content>\n"
        ));
    }

    write_author(xml, post, config, authors);

    // jekyll-feed prefers a singular category and appends tags as Atom categories.
    let fm = &post.front_matter;
    let categories = match fm.get("category").and_then(Value::as_str) {
        Some(category) => vec![category.to_owned()],
        None => extract_categories(fm),
    };
    for term in categories.into_iter().chain(extract_tags(fm)) {
        xml.push_str(&format!("    <category term=\"{}\"/>\n", xml_escape(&term)));
    }

    // An explicit excerpt (even an empty one) overrides the generated excerpt.
    let summary = fm
        .get("description")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .or_else(|| fm.get("excerpt").and_then(Value::as_str))
        .or(post.excerpt_html.as_deref())
        .or(post.excerpt.as_deref());
    if let Some(text) = summary.filter(|s| !s.is_empty()) {
        let text = strip_html_jekyll(text)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        xml.push_str(&format!(
            "    <summary type=\"html\">{}</summary>\n",
            xml_escape(&text)
        ));
    }

    xml.push_str("  </entry>\n");
}

/// Resolve post.author, post.authors[0], or site.author through site.data.authors.
fn write_author(
    xml: &mut String,
    post: &CollectionItem,
    config: &SiteConfig,
    authors: Option<&Value>,
) {
    let fm = &post.front_matter;
    let usable = |v: &&Value| v.as_str().is_some_and(|s| !s.is_empty()) || v.is_mapping();
    let author = fm
        .get("author")
        .filter(usable)
        .or_else(|| fm.get("authors")?.get(0).filter(usable))
        .or_else(|| config.extras.get("author"))
        .unwrap_or(&Value::Null);
    let author = author
        .as_str()
        .and_then(|key| authors?.get(key))
        .unwrap_or(author);
    let name = author
        .get("name")
        .and_then(Value::as_str)
        .or_else(|| author.as_str())
        .unwrap_or_default();

    // jekyll-feed emits a name even when no author was configured.
    xml.push_str("    <author>\n");
    xml.push_str(&format!("      <name>{}</name>\n", xml_escape(name)));
    for field in ["email", "uri"] {
        if let Some(value) = author
            .get(field)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            xml.push_str(&format!("      <{field}>{}</{field}>\n", xml_escape(value)));
        }
    }
    xml.push_str("    </author>\n");
}

/// Format a date string to RFC 3339 / Atom format, preserving original timezone.
///
/// D21: Preserves the original timezone offset from the date string.
/// - `"2024-01-15"` -> `"2024-01-15T00:00:00+00:00"` (no tz info, default to +00:00)
/// - `"2024-01-15 00:00:00 +0200"` -> `"2024-01-15T00:00:00+02:00"` (preserve tz)
/// - Already RFC 3339 -> returned as-is
fn format_date_to_rfc3339(date: &str) -> String {
    let trimmed = date.trim();
    // If it already contains 'T', assume it's already formatted
    if trimmed.contains('T') {
        return trimmed.to_string();
    }

    // Try "YYYY-MM-DD HH:MM:SS +HHMM" (Jekyll-style with space before offset)
    if let Ok(dt) = chrono::DateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S %z") {
        return dt.format("%Y-%m-%dT%H:%M:%S%:z").to_string();
    }

    // Try "YYYY-MM-DD HH:MM:SS" (no timezone -> use +00:00)
    if trimmed.len() > 10 && trimmed.contains(' ') {
        // Has time but no timezone
        if let Some((date_part, time_part)) = trimmed.split_once(' ') {
            // Check if there's a timezone offset after the time
            if let Some((time, _tz)) = time_part.split_once(' ') {
                // Already handled above by parse_from_str
                return format!("{date_part}T{time}+00:00");
            }
            return format!("{date_part}T{time_part}+00:00");
        }
    }

    // Date-only: append time and timezone
    format!("{trimmed}T00:00:00+00:00")
}

/// Escape XML special characters in a string.
fn xml_escape(s: &str) -> String {
    let mut result = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => result.push_str("&amp;"),
            '<' => result.push_str("&lt;"),
            '>' => result.push_str("&gt;"),
            '"' => result.push_str("&quot;"),
            '\'' => result.push_str("&apos;"),
            _ => result.push(ch),
        }
    }
    result
}

/// Generate the Atom feed and write it to `feed.xml` in the output directory.
///
/// # Errors
///
/// Returns `FeedError::WriteFile` if the file cannot be written.
pub fn write_atom_feed(
    posts: &[CollectionItem],
    config: &SiteConfig,
    options: &FeedOptions,
    output_dir: &Path,
) -> Result<(), FeedError> {
    write_atom_feed_at(
        posts,
        config,
        options,
        output_dir,
        &crate::build_time::BuildTime::now(),
    )
}

/// Generate and write the Atom feed using the frozen build clock.
pub fn write_atom_feed_at(
    posts: &[CollectionItem],
    config: &SiteConfig,
    options: &FeedOptions,
    output_dir: &Path,
    build_time: &crate::build_time::BuildTime,
) -> Result<(), FeedError> {
    write_atom_feed_with_authors_at(posts, config, options, output_dir, build_time, None)
}

/// Write the feed with optional author records from `site.data.authors`.
pub fn write_atom_feed_with_authors_at(
    posts: &[CollectionItem],
    config: &SiteConfig,
    options: &FeedOptions,
    output_dir: &Path,
    build_time: &crate::build_time::BuildTime,
    authors: Option<&Value>,
) -> Result<(), FeedError> {
    let xml = generate_atom_feed_with_authors(posts, config, options, build_time, authors);
    let feed_path = output_dir.join("feed.xml");

    if let Some(parent) = feed_path.parent() {
        fs::create_dir_all(parent).map_err(|e| FeedError::WriteFile {
            path: feed_path.display().to_string(),
            source: e,
        })?;
    }

    fs::write(&feed_path, xml).map_err(|e| FeedError::WriteFile {
        path: feed_path.display().to_string(),
        source: e,
    })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SiteConfig;
    use crate::frontmatter::FrontMatter;

    fn test_config() -> SiteConfig {
        SiteConfig {
            url: "https://example.com".to_string(),
            name: "Test Blog".to_string(),
            title: "Test Blog".to_string(),
            permalink: "/blog/:title.html".to_string(),
            ..Default::default()
        }
    }

    fn make_post(
        slug: &str,
        title: &str,
        date: &str,
        content: &str,
        description: Option<&str>,
        authors: Vec<&str>,
    ) -> CollectionItem {
        let mut fm = FrontMatter::new();
        fm.insert("title".into(), serde_yaml::Value::String(title.to_string()));
        if let Some(desc) = description {
            fm.insert(
                "description".into(),
                serde_yaml::Value::String(desc.to_string()),
            );
        }
        if authors.len() == 1 {
            fm.insert(
                "author".into(),
                serde_yaml::Value::String(authors[0].to_string()),
            );
        } else if !authors.is_empty() {
            let seq: Vec<serde_yaml::Value> = authors
                .iter()
                .map(|a| serde_yaml::Value::String(a.to_string()))
                .collect();
            fm.insert("authors".into(), serde_yaml::Value::Sequence(seq));
        }

        CollectionItem {
            slug: slug.to_string(),
            front_matter: fm,
            content: content.to_string(),
            html_content: format!("<p>{content}</p>"),
            excerpt: None,
            excerpt_html: None,
            url: format!("/blog/{slug}.html"),
            date: Some(date.to_string()),
            collection_name: "posts".to_string(),
            source_path: format!("_posts/{slug}.md"),
            id: format!("/posts/{slug}"),
        }
    }

    // ========================================================================
    // Basic feed structure
    // ========================================================================

    #[test]
    fn test_feed_has_xml_declaration() {
        let config = test_config();
        let posts = vec![];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"utf-8\"?>"));
    }

    #[test]
    fn test_feed_has_atom_namespace() {
        let config = test_config();
        let posts = vec![];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(xml.contains("xmlns=\"http://www.w3.org/2005/Atom\""));
    }

    #[test]
    fn test_feed_has_title() {
        let config = test_config();
        let posts = vec![];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(xml.contains("<title type=\"html\">Test Blog</title>"));
    }

    #[test]
    fn test_feed_has_self_link() {
        let config = test_config();
        let posts = vec![];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(xml.contains("href=\"https://example.com/feed.xml\" rel=\"self\""));
    }

    #[test]
    fn test_feed_has_alternate_link() {
        let config = test_config();
        let posts = vec![];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(xml.contains("href=\"https://example.com/\" rel=\"alternate\""));
    }

    #[test]
    fn test_feed_has_id() {
        let config = test_config();
        let posts = vec![];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(xml.contains("<id>https://example.com/feed.xml</id>"));
    }

    #[test]
    fn test_feed_has_generator() {
        let config = test_config();
        let posts = vec![];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(xml.contains("<generator"));
        assert!(xml.contains("rustkyll</generator>"));
    }

    #[test]
    fn test_feed_generator_uri_is_generic() {
        let config = test_config();
        let posts = vec![];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(
            !xml.contains("DataTalksClub"),
            "Feed generator URI should not contain org-specific references"
        );
        assert!(
            xml.contains("uri=\"https://github.com/rustkyll/rustkyll\""),
            "Feed generator URI should use generic rustkyll URL"
        );
    }

    // ========================================================================
    // Entries
    // ========================================================================

    #[test]
    fn test_feed_entry_has_title() {
        let config = test_config();
        let posts = vec![make_post(
            "hello",
            "Hello World",
            "2024-01-15",
            "content",
            None,
            vec!["alice"],
        )];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(xml.contains("<title type=\"html\">Hello World</title>"));
    }

    #[test]
    fn test_feed_entry_has_link() {
        let config = test_config();
        let posts = vec![make_post(
            "hello",
            "Hello World",
            "2024-01-15",
            "content",
            None,
            vec![],
        )];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(xml.contains("href=\"https://example.com/blog/hello.html\""));
    }

    #[test]
    fn test_feed_entry_has_published_date() {
        let config = test_config();
        let posts = vec![make_post(
            "hello",
            "Hello",
            "2024-01-15",
            "content",
            None,
            vec![],
        )];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(xml.contains("<published>2024-01-15T00:00:00+00:00</published>"));
    }

    #[test]
    fn test_feed_entry_has_updated_date() {
        let config = test_config();
        let posts = vec![make_post(
            "hello",
            "Hello",
            "2024-01-15",
            "content",
            None,
            vec![],
        )];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(xml.contains("<updated>2024-01-15T00:00:00+00:00</updated>"));
    }

    #[test]
    fn test_feed_entry_has_id() {
        let config = test_config();
        let posts = vec![make_post(
            "hello",
            "Hello",
            "2024-01-15",
            "content",
            None,
            vec![],
        )];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        // D22: Entry <id> uses URL without .html extension
        assert!(xml.contains("<id>https://example.com/blog/hello</id>"));
    }

    #[test]
    fn test_feed_entry_has_content() {
        let config = test_config();
        let posts = vec![make_post(
            "hello",
            "Hello",
            "2024-01-15",
            "My content",
            None,
            vec![],
        )];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        // D20: Content uses CDATA wrapping with xml:base attribute
        assert!(xml.contains("<content type=\"html\" xml:base="));
        assert!(xml.contains("<![CDATA["));
        assert!(xml.contains("My content"));
    }

    #[test]
    fn test_feed_entry_has_summary_from_description() {
        let config = test_config();
        let posts = vec![make_post(
            "hello",
            "Hello",
            "2024-01-15",
            "content",
            Some("A great post"),
            vec![],
        )];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(xml.contains("<summary type=\"html\">A great post</summary>"));
    }

    #[test]
    fn test_feed_entry_has_author() {
        let config = test_config();
        let posts = vec![make_post(
            "hello",
            "Hello",
            "2024-01-15",
            "content",
            None,
            vec!["alice"],
        )];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(xml.contains("<author>"));
        assert!(xml.contains("<name>alice</name>"));
    }

    #[test]
    fn test_feed_entry_author_from_authors_list() {
        let config = test_config();
        let posts = vec![make_post(
            "hello",
            "Hello",
            "2024-01-15",
            "content",
            None,
            vec!["bob", "charlie"],
        )];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(xml.contains("<name>bob</name>"));
    }

    #[test]
    fn entry_uses_site_author_tags_and_explicit_excerpt() {
        let mut config = test_config();
        config.extras.insert(
            "author".into(),
            serde_yaml::from_str("name: 'A & B'\nuri: 'https://example.com/?a=1&b=2'").unwrap(),
        );
        let mut post = make_post("one", "One", "2024-01-01", "Body", None, vec![]);
        post.front_matter.insert(
            "tags".into(),
            serde_yaml::from_str(r#"['R&D', 'A "quote" <here>']"#).unwrap(),
        );
        post.front_matter
            .insert("excerpt".into(), "<b>Short</b>  &\n sweet ]]>".into());
        post.excerpt_html = Some("<p>Body</p>".into());

        let xml = generate_atom_feed(&[post], &config, &FeedOptions::default());
        assert!(xml.contains("<name>A &amp; B</name>"));
        assert!(xml.contains("<uri>https://example.com/?a=1&amp;b=2</uri>"));
        assert!(xml.contains(r#"<category term="R&amp;D"/>"#));
        assert!(xml.contains(r#"<category term="A &quot;quote&quot; &lt;here&gt;"/>"#));
        assert!(xml.contains(r#"<summary type="html">Short &amp; sweet ]]&gt;</summary>"#));
    }

    #[test]
    fn entry_metadata_respects_precedence_and_stays_with_its_post() {
        let mut first = make_post("one", "One", "2024-01-02", "Body", None, vec![]);
        first.front_matter = serde_yaml::from_str(
            "author: {name: Jo, email: jo@example.org}
authors: [other]
category: Some News
categories: [ignored]
tags: a b
description: '<i>Preview</i>'
excerpt: ignored",
        )
        .unwrap();
        let mut second = make_post("two", "Two", "2024-01-01", "Body", Some(""), vec![]);
        second
            .front_matter
            .insert("categories".into(), "x y".into());
        second.excerpt_html = Some("<p>Rendered <strong>excerpt</strong></p>".into());

        let xml = generate_atom_feed(&[first, second], &test_config(), &FeedOptions::default());
        let entries: Vec<_> = xml.split("<entry>").skip(1).collect();
        assert_eq!(entries.len(), 2);
        assert!(entries[0].contains("<name>Jo</name>"));
        assert!(entries[0].contains("<email>jo@example.org</email>"));
        assert!(entries[0].contains(r#"<summary type="html">Preview</summary>"#));
        assert!(entries[1].contains("<name></name>"));
        assert!(entries[1].contains(r#"<summary type="html">Rendered excerpt</summary>"#));
        for (entry, expected) in entries
            .iter()
            .zip([&["Some News", "a", "b"][..], &["x", "y"]])
        {
            let terms: Vec<_> = entry
                .split(r#"<category term=""#)
                .skip(1)
                .map(|s| s.split('"').next().unwrap())
                .collect();
            assert_eq!(terms, expected);
        }
    }

    #[test]
    fn entry_resolves_first_author_in_site_data() {
        let post = make_post(
            "one",
            "One",
            "2024-01-01",
            "Body",
            None,
            vec!["guest", "other"],
        );
        let authors = serde_yaml::from_str("guest: {name: 'Guest & Co'}").unwrap();
        let mut xml = String::new();
        write_author(&mut xml, &post, &test_config(), Some(&authors));
        assert!(xml.contains("<name>Guest &amp; Co</name>"));
    }

    #[test]
    fn entry_with_empty_excerpt_omits_summary_and_missing_categories() {
        let mut post = make_post("one", "One", "2024-01-01", "Body", Some(""), vec![]);
        post.front_matter.insert("excerpt".into(), "".into());
        post.excerpt_html = Some("<p>Body</p>".into());
        let xml = generate_atom_feed(&[post], &test_config(), &FeedOptions::default());
        assert!(!xml.contains("<summary"));
        assert!(!xml.contains("<category"));
    }

    // ========================================================================
    // Sorting and limits
    // ========================================================================

    #[test]
    fn test_feed_posts_sorted_newest_first() {
        let config = test_config();
        let posts = vec![
            make_post("old", "Old Post", "2023-01-01", "old", None, vec![]),
            make_post("new", "New Post", "2024-06-15", "new", None, vec![]),
            make_post("mid", "Mid Post", "2024-01-15", "mid", None, vec![]),
        ];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        let new_pos = xml.find("New Post").expect("New Post should appear");
        let mid_pos = xml.find("Mid Post").expect("Mid Post should appear");
        let old_pos = xml.find("Old Post").expect("Old Post should appear");
        assert!(new_pos < mid_pos, "New should come before Mid");
        assert!(mid_pos < old_pos, "Mid should come before Old");
    }

    #[test]
    fn test_feed_respects_max_posts() {
        let config = test_config();
        let posts: Vec<CollectionItem> = (0..30)
            .map(|i| {
                make_post(
                    &format!("post-{i}"),
                    &format!("Post {i}"),
                    &format!("2024-01-{:02}", (i % 28) + 1),
                    "content",
                    None,
                    vec![],
                )
            })
            .collect();
        let options = FeedOptions { max_posts: 10 };
        let xml = generate_atom_feed(&posts, &config, &options);
        let entry_count = xml.matches("<entry>").count();
        assert_eq!(entry_count, 10);
    }

    #[test]
    fn test_feed_excludes_posts_without_date() {
        let config = test_config();
        let mut post_no_date =
            make_post("no-date", "No Date", "2024-01-01", "content", None, vec![]);
        post_no_date.date = None;
        let posts = vec![
            make_post(
                "with-date",
                "With Date",
                "2024-01-01",
                "content",
                None,
                vec![],
            ),
            post_no_date,
        ];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        let entry_count = xml.matches("<entry>").count();
        assert_eq!(entry_count, 1);
        assert!(xml.contains("With Date"));
        assert!(!xml.contains("No Date"));
    }

    // ========================================================================
    // XML escaping
    // ========================================================================

    #[test]
    fn test_xml_escape_ampersand() {
        assert_eq!(xml_escape("A & B"), "A &amp; B");
    }

    #[test]
    fn test_xml_escape_angle_brackets() {
        assert_eq!(xml_escape("<tag>"), "&lt;tag&gt;");
    }

    #[test]
    fn test_xml_escape_quotes() {
        assert_eq!(xml_escape("it's \"great\""), "it&apos;s &quot;great&quot;");
    }

    #[test]
    fn test_feed_escapes_title_with_special_chars() {
        let config = test_config();
        let posts = vec![make_post(
            "special",
            "Tips & Tricks: <Rust>",
            "2024-01-15",
            "content",
            None,
            vec![],
        )];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(xml.contains("Tips &amp; Tricks: &lt;Rust&gt;"));
    }

    // ========================================================================
    // Date formatting
    // ========================================================================

    #[test]
    fn test_format_date_only() {
        assert_eq!(
            format_date_to_rfc3339("2024-01-15"),
            "2024-01-15T00:00:00+00:00"
        );
    }

    #[test]
    fn test_format_already_rfc3339() {
        assert_eq!(
            format_date_to_rfc3339("2024-01-15T14:30:00+00:00"),
            "2024-01-15T14:30:00+00:00"
        );
    }

    // ========================================================================
    // Write to disk
    // ========================================================================

    #[test]
    fn test_write_atom_feed_creates_file() {
        let dir = tempfile::tempdir().unwrap();
        let config = test_config();
        let posts = vec![make_post(
            "hello",
            "Hello",
            "2024-01-15",
            "content",
            None,
            vec![],
        )];
        write_atom_feed(&posts, &config, &FeedOptions::default(), dir.path()).unwrap();
        let feed_path = dir.path().join("feed.xml");
        assert!(feed_path.exists());
        let content = fs::read_to_string(&feed_path).unwrap();
        assert!(content.starts_with("<?xml"));
        assert!(content.contains("<entry>"));
    }

    #[test]
    fn test_write_atom_feed_empty_posts() {
        let dir = tempfile::tempdir().unwrap();
        let config = test_config();
        write_atom_feed(&[], &config, &FeedOptions::default(), dir.path()).unwrap();
        let content = fs::read_to_string(dir.path().join("feed.xml")).unwrap();
        assert!(content.starts_with("<?xml"));
        assert!(!content.contains("<entry>"));
    }

    // ========================================================================
    // Feed updated time
    // ========================================================================

    #[test]
    fn test_feed_updated_uses_newest_post_date() {
        let config = test_config();
        let posts = vec![
            make_post("old", "Old", "2023-06-01", "old", None, vec![]),
            make_post("new", "New", "2024-03-15", "new", None, vec![]),
        ];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        // The first <updated> in the feed header should be the newest post date
        let feed_updated_start = xml.find("<updated>").unwrap();
        let feed_updated_end = xml[feed_updated_start..].find("</updated>").unwrap();
        let feed_updated = &xml[feed_updated_start + 9..feed_updated_start + feed_updated_end];
        assert_eq!(feed_updated, "2024-03-15T00:00:00+00:00");
    }

    // ========================================================================
    // Liquid tag handling in feed content
    // ========================================================================

    /// Helper: check if a string contains raw Liquid tags.
    fn contains_liquid_tags(s: &str) -> bool {
        s.contains("{{") || s.contains("{%") || s.contains("}}") || s.contains("%}")
    }

    #[test]
    fn test_feed_clean_content_no_liquid_tags() {
        let config = test_config();
        let posts = vec![make_post(
            "clean",
            "Clean Post",
            "2024-01-15",
            "Just plain content",
            None,
            vec!["alice"],
        )];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(
            !contains_liquid_tags(&xml),
            "Feed with clean content should not contain Liquid tags"
        );
    }

    #[test]
    fn test_feed_with_rendered_content_no_liquid_tags() {
        // Simulate the fix: html_content has been pre-rendered through Liquid
        let config = test_config();
        let mut post = make_post(
            "rendered",
            "Rendered Post",
            "2024-01-15",
            "Visit {{ site.url }}",
            None,
            vec![],
        );
        // After the fix, html_content would be the rendered result
        post.html_content = "<p>Visit https://example.com</p>".to_string();
        let xml = generate_atom_feed(&[post], &config, &FeedOptions::default());
        assert!(
            !contains_liquid_tags(&xml),
            "Feed should not contain Liquid tags when html_content is pre-rendered"
        );
        assert!(
            xml.contains("Visit https://example.com"),
            "Feed should contain the rendered content"
        );
    }

    #[test]
    fn test_feed_with_include_tag_rendered() {
        // Simulate: include tag was resolved before feed generation
        let config = test_config();
        let mut post = make_post(
            "include-post",
            "Include Post",
            "2024-01-15",
            "{% include footer.html %}",
            None,
            vec![],
        );
        // After Liquid rendering, include is resolved
        post.html_content = "<p>Footer content here</p>".to_string();
        let xml = generate_atom_feed(&[post], &config, &FeedOptions::default());
        assert!(
            !contains_liquid_tags(&xml),
            "Feed should not contain raw include tags"
        );
        assert!(xml.contains("Footer content here"));
    }

    #[test]
    fn test_feed_javascript_template_literals_not_false_positive() {
        // JavaScript template literals like ${var} should not be treated as Liquid tags
        let config = test_config();
        let mut post = make_post(
            "js-post",
            "JS Post",
            "2024-01-15",
            "some js code",
            None,
            vec![],
        );
        post.html_content = "<p>const msg = `Hello ${name}`;</p>".to_string();
        let xml = generate_atom_feed(&[post], &config, &FeedOptions::default());
        // ${} is not a Liquid tag pattern, so it should pass through fine
        assert!(
            !contains_liquid_tags(&xml),
            "JavaScript template literals should not be flagged as Liquid tags"
        );
        assert!(xml.contains("${name}"));
    }

    #[test]
    fn test_feed_mixed_posts_some_with_liquid_some_without() {
        // When all posts have been properly rendered, feed should be clean
        let config = test_config();
        let mut post_with_liquid = make_post(
            "liquid-post",
            "Liquid Post",
            "2024-01-15",
            "{{ site.url }}/page",
            None,
            vec![],
        );
        post_with_liquid.html_content = "<p>https://example.com/page</p>".to_string();

        let plain_post = make_post(
            "plain-post",
            "Plain Post",
            "2024-01-14",
            "No Liquid here",
            None,
            vec![],
        );

        let xml = generate_atom_feed(
            &[post_with_liquid, plain_post],
            &config,
            &FeedOptions::default(),
        );
        assert!(
            !contains_liquid_tags(&xml),
            "Feed with mixed posts should not contain Liquid tags after rendering"
        );
        assert!(xml.contains("https://example.com/page"));
        assert!(xml.contains("No Liquid here"));
    }

    // ========================================================================
    // Integration: real DataTalks.Club posts
    // ========================================================================

    #[test]
    fn test_feed_with_real_posts() {
        let site_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        let config = SiteConfig::from_file(&site_dir.join("_config.yml")).unwrap();
        let (posts, _errors) =
            crate::collection::load_collection("posts", &site_dir, &config).unwrap();

        // Should have some posts
        assert!(!posts.is_empty(), "Should load at least some posts");

        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());

        // Basic structure checks
        assert!(xml.starts_with("<?xml"));
        assert!(xml.contains("xmlns=\"http://www.w3.org/2005/Atom\""));
        assert!(xml.contains("<title type=\"html\">DataTalks.Club</title>"));
        assert!(xml.contains("https://datatalks.club/feed.xml"));
        assert!(xml.contains("<entry>"));

        // Should have at most DEFAULT_MAX_POSTS entries
        let entry_count = xml.matches("<entry>").count();
        assert!(entry_count <= DEFAULT_MAX_POSTS);
        assert!(entry_count > 0);

        // Each entry should have required Atom elements
        assert_eq!(
            xml.matches("<entry>").count(),
            xml.matches("</entry>").count()
        );
        assert_eq!(
            xml.matches("<entry>").count(),
            xml.matches("<published>").count()
        );
    }

    // ========================================================================
    // D18: Default feed entry count is 10 (not 20)
    // ========================================================================

    #[test]
    fn test_d18_default_max_posts_is_10() {
        assert_eq!(DEFAULT_MAX_POSTS, 10);
    }

    #[test]
    fn test_d18_default_options_limit_to_10() {
        let config = test_config();
        let posts: Vec<CollectionItem> = (0..30)
            .map(|i| {
                make_post(
                    &format!("post-{i}"),
                    &format!("Post {i}"),
                    &format!("2024-01-{:02}", (i % 28) + 1),
                    "content",
                    None,
                    vec![],
                )
            })
            .collect();
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        let entry_count = xml.matches("<entry>").count();
        assert_eq!(entry_count, 10, "Default feed should have 10 entries");
    }

    // ========================================================================
    // D19: Feed subtitle from site description
    // ========================================================================

    #[test]
    fn test_d19_subtitle_present_when_description_set() {
        let mut config = test_config();
        config.extras.insert(
            "description".to_string(),
            serde_yaml::Value::String("A great blog about testing".to_string()),
        );
        let posts = vec![];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(
            xml.contains("<subtitle>A great blog about testing</subtitle>"),
            "Feed should contain subtitle from config description"
        );
    }

    #[test]
    fn test_d19_no_subtitle_when_description_not_set() {
        let config = test_config();
        let posts = vec![];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(
            !xml.contains("<subtitle>"),
            "Feed should not contain subtitle when no description"
        );
    }

    #[test]
    fn test_d19_subtitle_from_tagline() {
        let mut config = test_config();
        config.extras.insert(
            "tagline".to_string(),
            serde_yaml::Value::String("My tagline".to_string()),
        );
        let xml = generate_atom_feed(&[], &config, &FeedOptions::default());
        assert!(xml.contains("<subtitle>My tagline</subtitle>"));
    }

    // ========================================================================
    // D20: Feed content uses CDATA wrapping
    // ========================================================================

    #[test]
    fn test_d20_content_uses_cdata() {
        let config = test_config();
        let posts = vec![make_post(
            "hello",
            "Hello",
            "2024-01-15",
            "Test content",
            None,
            vec![],
        )];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(
            xml.contains("<![CDATA["),
            "Content should use CDATA wrapping"
        );
        assert!(
            xml.contains("]]></content>"),
            "Content should end with CDATA close"
        );
    }

    #[test]
    fn test_d20_content_has_xml_base() {
        let config = test_config();
        let posts = vec![make_post(
            "hello",
            "Hello",
            "2024-01-15",
            "Test content",
            None,
            vec![],
        )];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(
            xml.contains("xml:base=\"https://example.com/blog/hello.html\""),
            "Content should have xml:base attribute"
        );
    }

    // ========================================================================
    // D21: Feed timezone preservation
    // ========================================================================

    #[test]
    fn test_d21_date_preserves_timezone_offset() {
        assert_eq!(
            format_date_to_rfc3339("2024-01-15 00:00:00 +0200"),
            "2024-01-15T00:00:00+02:00"
        );
    }

    #[test]
    fn test_d21_date_preserves_negative_offset() {
        assert_eq!(
            format_date_to_rfc3339("2024-06-15 23:30:00 -0500"),
            "2024-06-15T23:30:00-05:00"
        );
    }

    #[test]
    fn test_d21_date_only_uses_utc() {
        assert_eq!(
            format_date_to_rfc3339("2024-01-15"),
            "2024-01-15T00:00:00+00:00"
        );
    }

    #[test]
    fn test_d21_date_with_time_no_tz_uses_utc() {
        assert_eq!(
            format_date_to_rfc3339("2024-01-15 14:30:00"),
            "2024-01-15T14:30:00+00:00"
        );
    }

    // ========================================================================
    // D22: Feed entry ID without .html
    // ========================================================================

    #[test]
    fn test_d22_entry_id_without_html_extension() {
        let config = test_config();
        let posts = vec![make_post(
            "hello",
            "Hello",
            "2024-01-15",
            "content",
            None,
            vec![],
        )];
        let xml = generate_atom_feed(&posts, &config, &FeedOptions::default());
        assert!(
            xml.contains("<id>https://example.com/blog/hello</id>"),
            "Entry ID should not have .html extension"
        );
        assert!(
            !xml.contains("<id>https://example.com/blog/hello.html</id>"),
            "Entry ID should NOT have .html extension"
        );
    }
}
