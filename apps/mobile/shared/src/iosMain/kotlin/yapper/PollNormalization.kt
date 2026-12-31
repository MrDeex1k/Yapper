package yapper

import platform.Foundation.NSString
import platform.Foundation.precomposedStringWithCanonicalMapping

@Suppress("CAST_NEVER_SUCCEEDS")
internal actual fun pollNfc(text: String): String = (text as NSString).precomposedStringWithCanonicalMapping
