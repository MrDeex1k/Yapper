package yapper

import kotlin.test.Test
import kotlin.test.assertEquals

class MessageLinksTest {
    @Test
    fun addressesEndBeforeSentencePunctuation() {
        val cases = mapOf(
            "see https://a.pl/x_(y), ok" to listOf("https://a.pl/x_(y)"),
            "(https://a.pl)." to listOf("https://a.pl"),
            "HTTPS://A.pl/a?b=1&c=2!" to listOf("HTTPS://A.pl/a?b=1&c=2"),
            "https://a.b. https://c.d" to listOf("https://a.b", "https://c.d"),
            "http:// ... https://) javascript:alert(1) a.pl" to emptyList(),
        )
        for ((body, expected) in cases) assertEquals(expected, webAddresses(body).map(body::substring), body)
    }
}
