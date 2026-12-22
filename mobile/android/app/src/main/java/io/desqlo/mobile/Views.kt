package io.desqlo.mobile

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Image
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import io.desqlo.core.Device

private val navy = Color(0xFF0B1422)
private val mint = Color(0xFF62EBCD)
private val teal = Color(0xFF006B5C)
private val panel = RoundedCornerShape(20.dp)
private val edge = 20.dp
private val gap = 12.dp

@Composable
fun DesqloTheme(content: @Composable () -> Unit) {
    val colors = if (isSystemInDarkTheme()) darkColorScheme(
        primary = mint, onPrimary = navy, surface = navy, onSurface = Color(0xFFF1F6FF),
        surfaceVariant = Color(0xFF19283D), onSurfaceVariant = Color(0xFFBCCBDF),
        outline = Color(0xFF8C9DB2)
    ) else lightColorScheme(
        primary = teal, onPrimary = Color.White, surface = Color(0xFFF6F9FC), onSurface = navy,
        surfaceVariant = Color.White, onSurfaceVariant = Color(0xFF44556B)
    )
    MaterialTheme(colorScheme = colors) {
        Surface(Modifier.fillMaxSize()) {
            Box(Modifier.safeDrawingPadding().imePadding(), contentAlignment = Alignment.TopCenter) {
                content()
            }
        }
    }
}

@Composable
private fun Brand(title: String) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(gap)) {
        Image(painterResource(R.drawable.desqlo), null, Modifier.size(42.dp))
        Text(title, Modifier.semantics { heading() }, style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold)
    }
}

@Composable
private fun Hint(text: String) {
    Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
private fun Alert(text: String) {
    Text(text, Modifier.semantics { liveRegion = LiveRegionMode.Polite }, color = MaterialTheme.colorScheme.error)
}

@Composable
fun SignIn(server: String, setServer: (String) -> Unit, user: String, setUser: (String) -> Unit,
           password: String, setPassword: (String) -> Unit, busy: Boolean, error: String,
           login: () -> Unit, cancel: () -> Unit, demo: () -> Unit) {
    val ready = !busy && server.isNotBlank() && user.isNotBlank() && password.isNotEmpty()
    BackHandler(busy, cancel)
    BoxWithConstraints(Modifier.widthIn(max = 480.dp).fillMaxSize()) {
        val compact = maxHeight < 640.dp
        LazyColumn(contentPadding = PaddingValues(edge, if (compact) gap else 32.dp),
            verticalArrangement = Arrangement.spacedBy(if (compact) 8.dp else gap)) {
            item { Brand("Desqlo") }
            item {
                Text("Your computers", style = MaterialTheme.typography.headlineMedium, fontWeight = FontWeight.Bold)
                Hint("Preview only. Use a test account on a trusted gateway. Sign-in grants an owner session. Leaving clears this app session. Server logout is best effort.")
            }
            item { OutlinedTextField(server, setServer, Modifier.fillMaxWidth(), enabled = !busy,
                label = { Text("HTTPS gateway") }, placeholder = { Text("https://desk.example.com") },
                singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Next)) }
            item { OutlinedTextField(user, setUser, Modifier.fillMaxWidth(), enabled = !busy, singleLine = true,
                label = { Text("Username") }, keyboardOptions = KeyboardOptions(imeAction = ImeAction.Next)) }
            item { OutlinedTextField(password, setPassword, Modifier.fillMaxWidth(), enabled = !busy, singleLine = true,
                label = { Text("Password") }, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Done),
                keyboardActions = KeyboardActions(onDone = { if (ready) login() }),
                visualTransformation = PasswordVisualTransformation()) }
            if (error.isNotEmpty()) item { Alert(error) }
            item {
                Button(login, Modifier.fillMaxWidth().heightIn(min = 52.dp), enabled = ready) {
                    Text(if (busy) "Signing in…" else "Sign in")
                }
                if (busy) LinearProgressIndicator(Modifier.fillMaxWidth())
                TextButton(if (busy) cancel else demo, Modifier.fillMaxWidth()) {
                    Text(if (busy) "Cancel" else "Explore offline demo")
                }
            }
        }
    }
}

@Composable
private fun Status(device: Device) {
    val color = when (device.availability) {
        Availability.Online -> MaterialTheme.colorScheme.primary
        Availability.Offline -> MaterialTheme.colorScheme.onSurfaceVariant
        Availability.Quarantined -> MaterialTheme.colorScheme.error
    }
    Text(device.availability.name, color = color, style = MaterialTheme.typography.labelLarge)
}

@Composable
private fun Detail(device: Device, close: () -> Unit, modifier: Modifier) {
    LazyColumn(modifier, contentPadding = PaddingValues(edge), verticalArrangement = Arrangement.spacedBy(gap)) {
        item { TextButton(close) { Text("Back to devices") } }
        item {
            Text(device.label.ifBlank { device.hostname }, Modifier.semantics { heading() }, style = MaterialTheme.typography.headlineMedium)
            Status(device)
            if (device.quarantined) Alert("Access blocked. Review this computer on your gateway.")
        }
        item {
            Text("Host", style = MaterialTheme.typography.titleMedium)
            Hint(device.hostname)
            Hint(device.os)
        }
        item {
            Text("Device ID", style = MaterialTheme.typography.titleMedium)
            Hint(device.id)
        }
        item {
            Text("Reported capabilities", style = MaterialTheme.typography.titleMedium)
            Hint(if (device.capabilities.isEmpty()) "None reported" else "A capability does not grant access.")
        }
        items(device.capabilities) { Hint(it) }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun Fleet(devices: List<Device>, demo: Boolean, origin: String?, busy: Boolean, error: String,
          refresh: () -> Unit, exit: () -> Unit, open: () -> Unit) {
    var query by remember { mutableStateOf("") }
    var filter by remember { mutableStateOf<Availability?>(null) }
    var selected by remember { mutableStateOf<String?>(null) }
    val state = rememberLazyListState()
    val current = devices.firstOrNull { it.id == selected }
    val shown = remember(devices, query, filter) { devices.matching(query, filter) }
    BackHandler(current != null) { selected = null }
    BoxWithConstraints(Modifier.widthIn(max = 1080.dp).fillMaxSize()) {
        val split = maxWidth >= 760.dp && LocalDensity.current.fontScale <= 1.35f
        Row(Modifier.fillMaxSize(), horizontalArrangement = Arrangement.Center) {
            if (current == null || split) {
                LazyColumn(Modifier.weight(1f).widthIn(max = 660.dp), state = state,
                    contentPadding = PaddingValues(edge), verticalArrangement = Arrangement.spacedBy(gap)) {
                    item {
                        Brand(if (demo) "Offline demo" else "Devices")
                        Hint(if (demo) "Sample devices · No connection" else origin ?: "Signed in")
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(gap)) {
                            if (!demo) TextButton(refresh, enabled = !busy) { Text("Refresh") }
                            TextButton(exit) { Text(if (demo) "Exit demo" else "Sign out") }
                        }
                        if (busy) LinearProgressIndicator(Modifier.fillMaxWidth())
                        if (error.isNotEmpty()) Alert(error)
                    }
                    item {
                        Surface(shape = panel, color = Color(0xFF102C37), contentColor = Color.White) {
                            Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                Text("${devices.count { it.availability == Availability.Online }} of ${devices.size} online",
                                    style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold, color = mint)
                                val blocked = devices.count { it.quarantined }
                                if (blocked > 0) Text("$blocked quarantined", color = Color(0xFFFFC2BA))
                                if (!demo && origin != null) {
                                    Text("Browser access uses separate sign-in and ends this app session.", style = MaterialTheme.typography.bodyMedium)
                                    Button(open, colors = ButtonDefaults.buttonColors(containerColor = mint, contentColor = navy)) {
                                        Text("Open web dashboard")
                                    }
                                }
                            }
                        }
                    }
                    if (devices.isNotEmpty()) item {
                        OutlinedTextField(query, { query = it; selected = null }, Modifier.fillMaxWidth(),
                            singleLine = true, label = { Text("Search devices") })
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            for (option in listOf(null) + Availability.entries) {
                                FilterChip(selected = filter == option, onClick = { filter = option; selected = null },
                                    label = { Text(option?.name ?: "All") },
                                    colors = FilterChipDefaults.filterChipColors(selectedContainerColor = MaterialTheme.colorScheme.primary,
                                        selectedLabelColor = MaterialTheme.colorScheme.onPrimary))
                            }
                        }
                    }
                    if (shown.isEmpty()) item {
                        if (devices.isEmpty()) Hint("No devices yet. Enroll a computer from Desqlo Server.")
                        else {
                            Text("No matching devices")
                            TextButton({ filter = null; query = "" }) { Text("Clear filters") }
                        }
                    }
                    items(shown) { device ->
                        Surface(onClick = { selected = device.id }, shape = panel,
                            color = MaterialTheme.colorScheme.surfaceVariant,
                            contentColor = MaterialTheme.colorScheme.onSurface,
                            modifier = Modifier.fillMaxWidth()) {
                            Column(Modifier.padding(16.dp)) {
                                Status(device)
                                Text(device.label.ifBlank { device.hostname }, style = MaterialTheme.typography.titleMedium,
                                    fontWeight = FontWeight.Bold)
                                Hint("${device.hostname} · ${device.os}")
                            }
                        }
                    }
                }
            }
            if (current != null) key(current.id) { Detail(current, { selected = null }, Modifier.weight(1f)) }
        }
    }
}
