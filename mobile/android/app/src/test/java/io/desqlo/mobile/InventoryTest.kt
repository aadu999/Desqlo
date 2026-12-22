package io.desqlo.mobile

import org.junit.Assert.*
import org.junit.Test

class InventoryTest {
    @Test fun onlyExactHttpsOriginsCanOpen() {
        assertEquals("https://desk.example.com:9443/", browserOrigin(" https://desk.example.com:9443 "))
        for (invalid in listOf("http://desk", "https://user@desk", "https://desk/path",
            "https://desk?token=abc", "https://desk#tail", "https://desk:70000", "https://desk\\@bad")) {
            assertNull(invalid, browserOrigin(invalid))
        }
    }

    @Test fun searchAndAvailabilityCompose() {
        val devices = sampleFleet()
        assertEquals(2, devices.matching("", Availability.Online).size)
        assertEquals("Studio Mac", devices.matching(" STUDIO.LOCAL ", null).single().label)
        assertEquals("Lab desktop", devices.matching("ubuntu", Availability.Quarantined).single().label)
        assertTrue(devices.matching("Mac", Availability.Offline).isEmpty())
        assertEquals(Availability.Quarantined, devices.first().copy(quarantined = true).availability)
    }
}
