//! The English words that say nothing about a subject: articles, prepositions,
//! conjunctions, pronouns and auxiliary verbs. They are in almost every
//! description, so a search matches them in names only.

/// Whether `word` is a common word. `word` is folded: lower case, no accents,
/// no apostrophes.
pub fn is_common_word(word: &str) -> bool {
    matches!(
        word,
        // Articles and determiners.
        "a" | "an" | "the" | "this" | "that" | "these" | "those"
        // Prepositions.
        | "about" | "above" | "across" | "after" | "against" | "along" | "amid" | "among"
        | "around" | "as" | "at" | "before" | "behind" | "below" | "beneath" | "beside"
        | "between" | "beyond" | "by" | "down" | "during" | "for" | "from" | "in" | "inside"
        | "into" | "near" | "of" | "off" | "on" | "onto" | "out" | "outside" | "over" | "past"
        | "since" | "through" | "throughout" | "to" | "toward" | "towards" | "under" | "until"
        | "up" | "upon" | "via" | "with" | "within" | "without"
        // Conjunctions.
        | "and" | "but" | "if" | "nor" | "or" | "so" | "than" | "then" | "though" | "when"
        | "where" | "while"
        // Pronouns.
        | "he" | "her" | "him" | "his" | "i" | "it" | "its" | "my" | "our" | "she" | "their"
        | "them" | "they" | "we" | "what" | "which" | "who" | "whom" | "whose" | "you" | "your"
        // Auxiliary verbs.
        | "are" | "be" | "been" | "being" | "is" | "was" | "were" | "has" | "have" | "had"
    )
}
