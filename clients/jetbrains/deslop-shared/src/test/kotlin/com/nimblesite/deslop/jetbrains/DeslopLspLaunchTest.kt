package com.nimblesite.deslop.jetbrains

import java.nio.file.Path
import kotlin.test.Test
import kotlin.test.assertEquals

/** [JETBRAINS-SETTINGS] The launch carries the workspace root and nothing else (GH #83). */
internal class DeslopLspLaunchTest {
    @Test
    fun launchPassesOnlyTheWorkspaceRoot() {
        for (root in listOf("/workspace", "/work space/nested", ".")) {
            assertEquals(listOf(Path.of(root).toString()), buildLspParameters(Path.of(root)))
        }
    }
}
