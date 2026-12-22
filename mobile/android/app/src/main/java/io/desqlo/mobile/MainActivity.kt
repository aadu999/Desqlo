package io.desqlo.mobile

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.*
import io.desqlo.core.ClientException
import io.desqlo.core.Device
import io.desqlo.core.MobileClient
import java.util.concurrent.Executors

class MainActivity : ComponentActivity() {
    private val worker = Executors.newSingleThreadExecutor()
    private var epoch = 0
    private var client: MobileClient? = null
    private var fleet by mutableStateOf<List<Device>?>(null)
    private var server by mutableStateOf("")
    private var username by mutableStateOf("")
    private var password by mutableStateOf("")
    private var busy by mutableStateOf(false)
    private var error by mutableStateOf("")
    private var demo by mutableStateOf(false)

    private fun disconnect() {
        epoch++
        server = ""
        username = ""
        password = ""
        error = ""
        busy = false
        demo = false
        fleet = null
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
        if (busy || demo) return
        val generation = epoch
        val address = server.trim()
        val user = username
        val secret = password
        password = ""
        error = ""
        val login = client == null
        val active = try {
            client ?: MobileClient(address).also { client = it }
        } catch (_: ClientException) {
            server = ""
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
                    result.onSuccess { fleet = it }.onFailure {
                        disconnect()
                        if (login) {
                            server = address
                            username = user
                        }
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

    private fun openDashboard() {
        if (demo || fleet == null || client == null) return
        val origin = browserOrigin(server) ?: return
        runCatching {
            startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(origin)).addCategory(Intent.CATEGORY_BROWSABLE))
        }.onSuccess { disconnect() }.onFailure { error = "No browser available. Open your gateway on another device." }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        setContent {
            DesqloTheme {
                val devices = fleet
                if (devices == null) {
                    SignIn(server, { server = it }, username, { username = it }, password, { password = it },
                        busy, error, ::load, ::disconnect) {
                        disconnect()
                        demo = true
                        fleet = sampleFleet()
                    }
                } else {
                    Fleet(devices, demo, if (demo) null else browserOrigin(server), busy, error,
                        ::load, ::disconnect, ::openDashboard)
                }
            }
        }
    }
}
