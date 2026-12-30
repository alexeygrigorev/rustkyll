use liquid_core::model::ScalarCow;
use liquid_core::{
    Display_filter, Filter, FilterReflection, ParseFilter, Runtime, Value, ValueView,
};

/// Internal filter for `{% post_url %}`. The parser can compile includes
/// before the site is available, so resolve the name at render time.
#[derive(Clone, ParseFilter, FilterReflection)]
#[filter(
    name = "rustkyll_post_url",
    description = "Look up a post by its source path without the extension.",
    parsed(PostUrlFilter)
)]
pub(crate) struct PostUrl;

#[derive(Debug, Default, Display_filter)]
#[name = "rustkyll_post_url"]
struct PostUrlFilter;

impl Filter for PostUrlFilter {
    fn evaluate(&self, input: &dyn ValueView, runtime: &dyn Runtime) -> liquid_core::Result<Value> {
        let name = input.to_kstr();
        let target = name.strip_prefix('/').unwrap_or(&name);
        let posts = runtime.try_get(&[ScalarCow::new("site"), ScalarCow::new("posts")]);
        if let Some(posts) = posts.as_ref().and_then(|v| v.as_array()) {
            for post in posts.values().filter_map(|v| v.as_object()) {
                let Some(path) = post.get("path") else {
                    continue;
                };
                let path = path.to_kstr();
                let stem = path
                    .strip_prefix("_posts/")
                    .and_then(|p| p.rsplit_once('.'));
                if stem.is_some_and(|(stem, _)| stem == target) {
                    if let Some(url) = post.get("url").filter(|url| url.is_scalar()) {
                        return Ok(url.to_value());
                    }
                }
            }
        }

        // Preserve Rustkyll's lenient fallback when no post matches.
        Ok(Value::scalar(fallback_url(&name)))
    }
}

pub(crate) fn fallback_url(name: &str) -> String {
    let mut parts = name.splitn(4, '-');
    if let (Some(year), Some(month), Some(day), Some(title)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    {
        if year.len() == 4 && month.len() == 2 && day.len() == 2 {
            return format!("/{year}/{month}/{day}/{title}/");
        }
    }
    format!("/{name}")
}
