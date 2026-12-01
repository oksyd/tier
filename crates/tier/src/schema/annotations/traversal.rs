use std::collections::BTreeSet;

use serde_json::Value;

use crate::FieldMetadata;
use crate::path::parse_array_index_segment;
use crate::schema::core::inlined_schema_ref;

use super::field::annotate_schema_node;

pub(super) fn annotate_schema_path(
    schema: &mut Value,
    root: &Value,
    path: &str,
    explicit_array_segments: &BTreeSet<usize>,
    field: &FieldMetadata,
) {
    SchemaAnnotation {
        root,
        segments: path
            .split('.')
            .filter(|segment| !segment.is_empty())
            .collect(),
        explicit_arrays: explicit_array_segments,
        field,
        active_refs: BTreeSet::new(),
    }
    .apply(schema, 0);
}

struct SchemaAnnotation<'a> {
    root: &'a Value,
    segments: Vec<&'a str>,
    explicit_arrays: &'a BTreeSet<usize>,
    field: &'a FieldMetadata,
    active_refs: BTreeSet<(usize, String)>,
}

impl SchemaAnnotation<'_> {
    fn apply(&mut self, node: &mut Value, depth: usize) {
        let Some(&segment) = self.segments.get(depth) else {
            annotate_schema_node(node, self.field);
            return;
        };
        if let Some(reference) = node.get("$ref").and_then(Value::as_str)
            && let Some(inlined) = inlined_schema_ref(node, self.root)
        {
            // A recursive type may legitimately reappear after consuming a
            // path segment. Only a repeat at the same depth closes a cycle.
            let key = (depth, reference.to_owned());
            if self.active_refs.insert(key.clone()) {
                *node = inlined;
                self.apply(node, depth);
                self.active_refs.remove(&key);
            }
            return;
        }
        let Some(object) = node.as_object_mut() else {
            return;
        };

        if segment == "*" {
            for keyword in ["properties", "patternProperties"] {
                if let Some(children) = object.get_mut(keyword).and_then(Value::as_object_mut) {
                    for child in children.values_mut() {
                        self.apply(child, depth + 1);
                    }
                }
            }

            for keyword in ["prefixItems", "items"] {
                let Some(child) = object.get_mut(keyword) else {
                    continue;
                };
                match child {
                    Value::Array(children) => {
                        for child in children {
                            self.apply(child, depth + 1);
                        }
                    }
                    _ if keyword == "items" => self.apply(child, depth + 1),
                    _ => {}
                }
            }

            let legacy_tuple = object.get("items").is_some_and(Value::is_array);
            for keyword in ["additionalProperties", "additionalItems", "contains"] {
                if keyword == "additionalItems" && !legacy_tuple {
                    continue;
                }
                if let Some(child) = object.get_mut(keyword).filter(|child| child.is_object()) {
                    self.apply(child, depth + 1);
                }
            }
        } else {
            if !self.explicit_arrays.contains(&depth)
                && let Some(child) = object
                    .get_mut("properties")
                    .and_then(Value::as_object_mut)
                    .and_then(|properties| properties.get_mut(segment))
            {
                self.apply(child, depth + 1);
            }
            if let Ok(index) = parse_array_index_segment(segment) {
                for keyword in ["prefixItems", "items"] {
                    if let Some(child) = object
                        .get_mut(keyword)
                        .and_then(Value::as_array_mut)
                        .and_then(|items| items.get_mut(index))
                    {
                        self.apply(child, depth + 1);
                    }
                }
            }
        }

        for keyword in ["allOf", "anyOf", "oneOf"] {
            if let Some(children) = object.get_mut(keyword).and_then(Value::as_array_mut) {
                for child in children {
                    self.apply(child, depth);
                }
            }
        }
        for keyword in ["if", "then", "else"] {
            if let Some(child) = object.get_mut(keyword) {
                self.apply(child, depth);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::schema::annotations::annotate_json_schema;
    use crate::{ConfigMetadata, FieldMetadata};
    use serde_json::json;

    #[test]
    fn chained_references_and_conditionals_receive_field_metadata() {
        let schema = json!({
            "properties": {"db": {"$ref": "#/$defs/A"}},
            "$defs": {
                "A": {"$ref":"#/$defs/B"},
                "B": {"then": {"properties": {"token": {"default": "private-example"}}}}
            }
        });
        let metadata = ConfigMetadata::from_fields([FieldMetadata::new("db.token").secret()]);
        let annotated = annotate_json_schema(&schema, &metadata);
        let token = &annotated["properties"]["db"]["then"]["properties"]["token"];
        assert_eq!(token["writeOnly"], true);
        assert_eq!(token["default"], "<secret>");
        assert!(!annotated.to_string().contains("private-example"));
    }
}
