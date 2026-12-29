//! `list_value(...)` expressions with one element per indexed field.

use crate::sql_template::Sql;

pub(super) fn field_list(field_count: usize, element: impl Fn(usize) -> String) -> Sql {
    let elements: Vec<String> = (0..field_count).map(element).collect();
    Sql::trusted(format!("list_value({})", elements.join(", ")))
}

pub(super) fn field_length_aggregates(field_count: usize) -> Sql {
    field_list(field_count, |field_id| {
        format!("count(*) FILTER (WHERE fieldid = {field_id})::BIGINT")
    })
}

pub(super) fn zero_field_lengths(field_count: usize) -> Sql {
    field_list(field_count, |_| "0::BIGINT".to_owned())
}

pub(super) fn total_field_length(field_id: usize) -> String {
    format!(
        "coalesce(sum(list_extract(docs.field_lens, {})), 0)::HUGEINT",
        field_id + 1
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_one_element_per_field() {
        assert_eq!(zero_field_lengths(1).to_string(), "list_value(0::BIGINT)");
        assert_eq!(
            field_length_aggregates(2).to_string(),
            "list_value(count(*) FILTER (WHERE fieldid = 0)::BIGINT, count(*) FILTER (WHERE fieldid = 1)::BIGINT)"
        );
    }
}
