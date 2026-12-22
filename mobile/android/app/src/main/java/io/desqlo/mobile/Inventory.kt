package io.desqlo.mobile

import io.desqlo.core.Device
import java.net.URI

enum class Availability { Online, Offline, Quarantined }

val Device.availability: Availability get() = when {
    quarantined -> Availability.Quarantined
    online -> Availability.Online
    else -> Availability.Offline
}

fun List<Device>.matching(search: String, filter: Availability?): List<Device> {
    val term = search.trim()
    return filter { device ->
        (filter == null || filter == device.availability) &&
            listOf(device.label, device.hostname, device.os).any { it.contains(term, ignoreCase = true) }
    }
}

// Browser handoff accepts only a literal, validated HTTPS origin, never data from a device.
fun browserOrigin(input: String): String? = runCatching {
    val uri = URI(input.trim())
    require(uri.scheme == "https" && !uri.host.isNullOrBlank())
    require(uri.rawUserInfo == null && uri.rawQuery == null && uri.rawFragment == null)
    require(uri.rawPath == "" || uri.rawPath == "/")
    require(uri.port == -1 || uri.port in 1..65535)
    URI("https", null, uri.host, uri.port, "/", null, null).toASCIIString()
}.getOrNull()

fun sampleFleet() = listOf(
    Device("1", "Studio Mac", "studio.local", "macOS", true, false, listOf("Screen", "Clipboard", "Codex")),
    Device("2", "Build runner", "build-02.local", "Ubuntu", true, false, listOf("Terminal", "OpenCode")),
    Device("3", "Travel laptop", "travel.local", "Windows", false, false, emptyList()),
    Device("4", "Lab desktop", "lab.local", "Ubuntu", false, true, emptyList())
)
