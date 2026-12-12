package io.desqlo.mobile

import android.os.Bundle
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import io.desqlo.core.ClientException
import io.desqlo.core.Device
import io.desqlo.core.MobileClient
import java.util.concurrent.Executors

class MainActivity : ComponentActivity() {
    private val worker = Executors.newSingleThreadExecutor()
    private var epoch = 0
    private var client by mutableStateOf<MobileClient?>(null)
    private var devices by mutableStateOf(emptyList<Device>())
    private var server by mutableStateOf("")
    private var username by mutableStateOf("")
    private var password by mutableStateOf("")
    private var busy by mutableStateOf(false)
    private var error by mutableStateOf("")

    private fun disconnect() {
        epoch++
        password = ""
        error = ""
        busy = false
        devices = emptyList()
        client?.let { active ->
            worker.execute {
                runCatching { active.signOut() }
                active.close()
            }
        }
        client = null
    }

    override fun onStop() {
        disconnect()
        super.onStop()
    }

    override fun onDestroy() {
        worker.shutdown()
        super.onDestroy()
    }

    private fun load() {
        if (busy) return
        val generation = epoch
        val user = username
        val secret = password
        password = ""
        error = ""
        val login = client == null
        val active = try {
            client ?: MobileClient(server.trim()).also { client = it }
        } catch (_: ClientException) {
            error = "Enter an HTTPS address without a path or credentials."
            return
        }
        busy = true
        worker.execute {
            val result = runCatching {
                if (login) active.signIn(user, secret)
                active.devices()
            }
            runOnUiThread {
                if (generation == epoch) {
                    busy = false
                    result.onSuccess { devices = it }.onFailure {
                        disconnect()
                        error = when (it) {
                            is ClientException.Unauthorized -> "Check your credentials and sign in again."
                            is ClientException.RateLimited -> "Too many attempts. Try again later."
                            is ClientException.Transport -> "Check the network and HTTPS certificate."
                            else -> "Unable to load devices. Check the Desqlo server address."
                        }
                    }
                }
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        setContent {
            MaterialTheme(colorScheme = lightColorScheme(primary = Color(0xff006b60))) {
                Surface(Modifier.fillMaxSize()) {
                    LazyColumn(
                        Modifier.safeDrawingPadding().imePadding(),
                        contentPadding = PaddingValues(24.dp),
                        verticalArrangement = Arrangement.spacedBy(14.dp)
                    ) {
                        item { Text("DESQLO", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary) }
                        if (client == null) {
                            item { Text("Sign in", style = MaterialTheme.typography.headlineLarge) }
                            item { OutlinedTextField(server, { server = it }, Modifier.fillMaxWidth(),
                                label = { Text("Server") }, placeholder = { Text("https://desk.example.com") },
                                singleLine = true, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri)) }
                            item { OutlinedTextField(username, { username = it }, Modifier.fillMaxWidth(),
                                label = { Text("Username") }, singleLine = true) }
                            item { OutlinedTextField(password, { password = it }, Modifier.fillMaxWidth(),
                                label = { Text("Password") }, singleLine = true,
                                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                                visualTransformation = PasswordVisualTransformation()) }
                            if (error.isNotEmpty()) item { Text(error, color = MaterialTheme.colorScheme.error) }
                            item { Button(onClick = ::load, modifier = Modifier.fillMaxWidth(),
                                enabled = server.isNotBlank() && username.isNotBlank() && password.isNotEmpty()) {
                                Text("View devices")
                            } }
                            item { Text("Use a trusted server. Leaving the app signs you out.") }
                        } else {
                            item { Text("Devices", style = MaterialTheme.typography.headlineLarge) }
                            item { Text(server.trim()) }
                            item { Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                Button(onClick = ::load, enabled = !busy) { Text("Refresh") }
                                TextButton(onClick = ::disconnect) { Text("Sign out") }
                            } }
                            if (busy) item { LinearProgressIndicator(Modifier.fillMaxWidth()) }
                            else item { Text(if (devices.isEmpty()) "No enrolled devices" else
                                "${devices.count { it.online }} of ${devices.size} online") }
                            items(devices) { device ->
                                Card(Modifier.fillMaxWidth()) {
                                    Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                                        Text(device.label, style = MaterialTheme.typography.titleMedium)
                                        Text("${device.hostname} · ${device.os}")
                                        Text(when {
                                            device.quarantined -> "Quarantined"
                                            device.online -> "Online"
                                            else -> "Offline"
                                        }, color = if (device.quarantined) MaterialTheme.colorScheme.error
                                            else MaterialTheme.colorScheme.primary)
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
