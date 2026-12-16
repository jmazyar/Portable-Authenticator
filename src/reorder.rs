//! Maps a drag and drop in the shown cards onto the full account order.

/// Where `item` goes when it is dropped at `to` in `shown`, a subset of `order` kept in
/// the same order (search results or favorites).
///
/// Returns `(from, to)` for `order`: remove the item at `from`, then insert it at `to`.
/// It lands just before the shown card it was dropped on when moving up, or just after
/// it when moving down, so the cards that aren't shown keep their places. `None` means
/// nothing changes.
pub fn destination<T: PartialEq>(
    order: &[T],
    shown: &[T],
    item: &T,
    to: usize,
) -> Option<(usize, usize)> {
    let from_shown = shown.iter().position(|s| s == item)?;
    let to_shown = to.min(shown.len().checked_sub(1)?);
    if to_shown == from_shown {
        return None;
    }
    let from = order.iter().position(|o| o == item)?;
    let neighbour = &shown[to_shown];
    let mut target = order.iter().position(|o| o == neighbour)?;
    if target > from {
        // The neighbour shifts back once the item is taken out.
        target -= 1;
    }
    let to = if to_shown > from_shown {
        target + 1
    } else {
        target
    };
    (to != from).then_some((from, to))
}

#[cfg(test)]
mod tests {
    use super::destination;

    fn apply(order: &[&str], shown: &[&str], item: &str, to: usize) -> Vec<String> {
        let mut order: Vec<String> = order.iter().map(|s| (*s).to_owned()).collect();
        let shown: Vec<String> = shown.iter().map(|s| (*s).to_owned()).collect();
        if let Some((from, to)) = destination(&order, &shown, &item.to_owned(), to) {
            let moved = order.remove(from);
            order.insert(to, moved);
        }
        order
    }

    const ALL: [&str; 5] = ["a", "b", "c", "d", "e"];

    #[test]
    fn moves_within_the_full_list() {
        assert_eq!(apply(&ALL, &ALL, "a", 2), ["b", "c", "a", "d", "e"]);
        assert_eq!(apply(&ALL, &ALL, "a", 4), ["b", "c", "d", "e", "a"]);
        assert_eq!(apply(&ALL, &ALL, "e", 0), ["e", "a", "b", "c", "d"]);
        assert_eq!(apply(&ALL, &ALL, "d", 1), ["a", "d", "b", "c", "e"]);
    }

    #[test]
    fn dropping_in_place_changes_nothing() {
        assert_eq!(destination(&ALL, &ALL, &"c", 2), None);
        assert_eq!(destination(&ALL, &ALL, &"z", 0), None);
        assert_eq!(destination::<&str>(&ALL, &[], &"a", 0), None);
    }

    #[test]
    fn clamps_past_the_end() {
        assert_eq!(apply(&ALL, &ALL, "b", 99), ["a", "c", "d", "e", "b"]);
    }

    #[test]
    fn places_relative_to_the_shown_neighbour() {
        let shown = ["b", "d", "e"];
        // Down: just after "e", the card it was dropped on.
        assert_eq!(apply(&ALL, &shown, "b", 2), ["a", "c", "d", "e", "b"]);
        // Down onto "d": after it, hidden "c" stays before "d".
        assert_eq!(apply(&ALL, &shown, "b", 1), ["a", "c", "d", "b", "e"]);
        // Up onto "b": just before it, hidden "a" stays first.
        assert_eq!(apply(&ALL, &shown, "e", 0), ["a", "e", "b", "c", "d"]);
        // Up onto "d": before it, after hidden "c".
        assert_eq!(apply(&ALL, &shown, "e", 1), ["a", "b", "c", "e", "d"]);
    }

    #[test]
    fn keeps_shown_order_as_dropped() {
        let shown = ["a", "c", "e"];
        for item in shown {
            for to in 0..shown.len() {
                let order = apply(&ALL, &shown, item, to);
                let visible: Vec<&str> = order
                    .iter()
                    .map(String::as_str)
                    .filter(|s| shown.contains(s))
                    .collect();
                let mut expected: Vec<&str> =
                    shown.iter().copied().filter(|s| *s != item).collect();
                expected.insert(to, item);
                assert_eq!(visible, expected, "{item} to {to}");
            }
        }
    }
}
