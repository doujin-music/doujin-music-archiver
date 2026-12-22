package io.github.silverash.doujin

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp

@Composable
internal fun Settings(model: CatalogModel) {
    val colors = MaterialTheme.colorScheme
    val focus = LocalFocusManager.current
    val defaultServer = model.defaultServer
    var address by rememberSaveable(model.server) { mutableStateOf(model.server ?: defaultServer.orEmpty()) }
    val connect = {
        focus.clearFocus()
        model.connect(address)
    }
    val cardShape = RoundedCornerShape(12.dp)
    val panel = Modifier
        .fillMaxWidth()
        .background(colors.surface, cardShape)
        .border(1.dp, colors.outlineVariant, cardShape)
        .padding(16.dp)
    Column(
        Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Column(panel, verticalArrangement = Arrangement.spacedBy(12.dp)) {
            SectionTitle("曲库服务") {
                Glyph(AppIcon.Cloud, Modifier.size(18.dp), tint = colors.onSurfaceVariant)
            }
            Text(
                when (model.server) {
                    null -> "正在浏览示例专辑。连接后可查询自己的曲库。"
                    defaultServer -> "当前使用默认曲库。"
                    else -> "当前曲库  ${model.server}"
                },
                color = colors.onSurfaceVariant,
                style = MaterialTheme.typography.bodySmall,
            )
            OutlinedTextField(
                value = address,
                onValueChange = {
                    model.cancelConnection()
                    address = it
                },
                label = { Text("服务器地址（HTTP 或 HTTPS）") },
                placeholder = { Text(defaultServer ?: "https://music.example.com") },
                modifier = Modifier.fillMaxWidth(),
                shape = RoundedCornerShape(8.dp),
                isError = model.connectionError != null,
                singleLine = true,
                keyboardOptions = KeyboardOptions(
                    keyboardType = KeyboardType.Uri,
                    imeAction = ImeAction.Done,
                ),
                keyboardActions = KeyboardActions(onDone = { connect() }),
            )
            if (address.trimStart().startsWith("http:", ignoreCase = true)) {
                Text(
                    "HTTP 不加密，搜索和浏览内容可能被读取或篡改。",
                    color = colors.onSurfaceVariant,
                    style = MaterialTheme.typography.bodySmall,
                )
            }
            model.connectionError?.let {
                Text(it, color = colors.error, style = MaterialTheme.typography.bodySmall)
            }
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(
                    onClick = connect,
                    enabled = !model.checking && address.isNotBlank(),
                    shape = RoundedCornerShape(8.dp),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = colors.onSurface,
                        contentColor = colors.surface,
                    ),
                ) {
                    if (model.checking) {
                        CircularProgressIndicator(
                            Modifier.size(16.dp),
                            color = colors.surface,
                            strokeWidth = 2.dp,
                        )
                    } else {
                        Text("连接并保存")
                    }
                }
                if (defaultServer != null && address != defaultServer) {
                    TextButton(
                        onClick = {
                            address = defaultServer
                            connect()
                        },
                        enabled = !model.checking,
                    ) { Text("连接默认曲库") }
                }
                if (model.server != null) {
                    TextButton(onClick = model::showSample) { Text("浏览示例") }
                }
            }
        }
        Column(panel, verticalArrangement = Arrangement.spacedBy(10.dp)) {
            SectionTitle("外观")
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Appearance.entries.forEach { mode ->
                    FilterChip(
                        selected = model.appearance == mode,
                        onClick = { model.changeAppearance(mode) },
                        label = { Text(mode.title) },
                        leadingIcon = { Glyph(mode.icon, modifier = Modifier.size(15.dp)) },
                        shape = RoundedCornerShape(8.dp),
                        colors = FilterChipDefaults.filterChipColors(
                            selectedContainerColor = colors.onSurface,
                            selectedLabelColor = colors.surface,
                            selectedLeadingIconColor = colors.surface,
                        ),
                    )
                }
            }
        }
        Text(
            "收藏保存在此设备，不同曲库各自独立。",
            Modifier.padding(horizontal = 4.dp),
            color = colors.onSurfaceVariant,
            style = MaterialTheme.typography.bodySmall,
        )
    }
}
