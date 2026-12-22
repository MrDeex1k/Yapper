package yapper

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse

class UnreadTest {
    @Test
    fun marksOtherChannelsUntilTheyAreReadHereOrElsewhere() {
        val unread = Unread()
        unread.show("general")
        unread.announce("general", 1)
        unread.announce("games", 4)
        unread.announce("music", 5)
        assertEquals(setOf("games", "music"), unread.channels)
        unread.readElsewhere("games", 3)
        assertEquals(setOf("games", "music"), unread.channels, "read before the newest message")
        unread.readElsewhere("games", 4)
        unread.show("music")
        assertEquals(emptySet(), unread.channels)
    }

    @Test
    fun changesDuringARefreshWinOverItsAnswer() {
        val unread = Unread()
        unread.show("general")
        unread.refreshed(listOf("general", "games", "music"))
        assertEquals(setOf("games", "music"), unread.channels)
        unread.refreshing()
        unread.readElsewhere("games", 9)
        unread.announce("news", 10)
        unread.refreshed(listOf("games"))
        assertEquals(setOf("news"), unread.channels)
        unread.refreshing()
        unread.refreshed(emptyList())
        assertEquals(emptySet(), unread.channels)
    }

    @Test
    fun reportsEachPositionOnceUntilItFails() {
        val unread = Unread()
        unread.seen("general", 3)
        unread.seen("general", 5)
        assertEquals(mapOf("general" to 5L), unread.takeReports())
        unread.seen("general", 5)
        assertFalse(unread.hasReports)
        unread.failed("general", 5)
        assertEquals(mapOf("general" to 5L), unread.takeReports())
        unread.seen("general", 6)
        unread.failed("general", 5)
        assertEquals(mapOf("general" to 6L), unread.takeReports())
    }
}
