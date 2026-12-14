/// Format anyhow::Error in multi-line, different from its default Display::fmt.
pub fn format_error(error: &anyhow::Error) -> String {
    error
        .chain()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}
