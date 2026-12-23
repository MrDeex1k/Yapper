package yapper

private val ADDRESS = Regex("""https?://[^\s<>"]+""", RegexOption.IGNORE_CASE)
private const val SENTENCE_END = ".,;:!?'”’»…]}*"

/** Positions of web addresses in a message, without the punctuation of the sentence around them. */
fun webAddresses(body: String): List<IntRange> = ADDRESS.findAll(body).mapNotNull { match ->
    var address = match.value
    while (address.last() in SENTENCE_END ||
        // Parentheses can belong to an address, but only in pairs.
        address.last() == ')' && address.count { it == ')' } > address.count { it == '(' }
    ) address = address.dropLast(1)
    val host = address.substringAfter("://", "").firstOrNull()
    if (host == null || !host.isLetterOrDigit() && host != '[') null
    else match.range.first until match.range.first + address.length
}.toList()
