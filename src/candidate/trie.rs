use std::collections::BTreeMap;

#[derive(Debug, Default)]
struct TrieNode {
    children: BTreeMap<char, usize>,
    terminal_word_ids: Vec<usize>,
}

/// A character-based prefix trie.
///
/// Insert normalized keys (for example, keys produced by
/// `dictionary::normalize_text`). IDs are supplied by the caller and are
/// returned by `prefix_search`.
#[derive(Debug)]
pub struct Trie {
    nodes: Vec<TrieNode>,
}

impl Default for Trie {
    fn default() -> Self {
        Self {
            nodes: vec![TrieNode::default()],
        }
    }
}

impl Trie {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, key: &str, word_id: usize) {
        if key.is_empty() {
            return;
        }

        let mut node_index = 0;

        for character in key.chars() {
            // Copy the index out before mutating `self.nodes` so no map
            // borrow is held while the vector may reallocate.
            let existing_index = self.nodes[node_index].children.get(&character).copied();

            let next_index = match existing_index {
                Some(index) => index,
                None => {
                    let index = self.nodes.len();
                    self.nodes.push(TrieNode::default());
                    self.nodes[node_index].children.insert(character, index);
                    index
                }
            };

            node_index = next_index;
        }

        let terminal_ids = &mut self.nodes[node_index].terminal_word_ids;
        if !terminal_ids.contains(&word_id) {
            terminal_ids.push(word_id);
        }
    }

    /// Return IDs for every key beginning with `prefix`.
    ///
    /// IDs are sorted numerically so callers that assign IDs in dictionary
    /// order get deterministic results independent of hash/map iteration.
    pub fn prefix_search(&self, prefix: &str) -> Vec<usize> {
        let mut node_index = 0;

        for character in prefix.chars() {
            let Some(next_index) = self.nodes[node_index].children.get(&character) else {
                return Vec::new();
            };
            node_index = *next_index;
        }

        let mut pending = vec![node_index];
        let mut results = Vec::new();

        while let Some(current_index) = pending.pop() {
            let node = &self.nodes[current_index];
            results.extend(node.terminal_word_ids.iter().copied());
            pending.extend(node.children.values().copied());
        }

        results.sort_unstable();
        results.dedup();
        results
    }

    #[cfg(test)]
    fn node_count(&self) -> usize {
        self.nodes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::Trie;

    #[test]
    fn finds_exact_and_longer_prefix_matches() {
        let mut trie = Trie::new();
        trie.insert("xin", 0);
        trie.insert("xin chào", 1);
        trie.insert("xin lỗi", 2);
        trie.insert("chào bạn", 3);

        assert_eq!(trie.prefix_search("xin"), vec![0, 1, 2]);
        assert_eq!(trie.prefix_search("xin c"), vec![1]);
        assert_eq!(trie.prefix_search("không có"), Vec::<usize>::new());
    }

    #[test]
    fn supports_vietnamese_unicode_characters() {
        let mut trie = Trie::new();
        trie.insert("điện thoại", 7);
        trie.insert("điều hòa", 8);

        assert_eq!(trie.prefix_search("điện"), vec![7]);
        assert_eq!(trie.prefix_search("đi"), vec![7, 8]);
    }

    #[test]
    fn ignores_empty_keys_and_deduplicates_ids() {
        let mut trie = Trie::new();
        trie.insert("", 1);
        trie.insert("xin", 2);
        trie.insert("xin", 2);

        assert_eq!(trie.prefix_search(""), vec![2]);
        assert_eq!(trie.node_count(), 4);
    }
}
