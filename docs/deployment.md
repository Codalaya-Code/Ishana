# Deployment

How to run Ishana on a Linux server that other computers connect to.

> [!WARNING]
> **Ishana 0.1.0 is for trials, not for production.** All data is lost when the server stops or restarts. There is also no limit on connections or on the total size of the data, so let in only people you trust, for example through a private network or a firewall.

## Before you start

- Install the server as in the [quickstart](./quickstart.md#1-install-the-server).
- Make at least one [access key](./configuration.md#access-keys). A server that others can reach must not be in open mode.
- Have a domain name that points to the server, for HTTPS.

## 1. Install the program and its settings

```bash
sudo install -m 755 ishana-server /usr/local/bin/
sudo mkdir -p /etc/ishana
sudo install -m 644 ishana.toml /etc/ishana/ishana.toml
```

Keep `listen = "127.0.0.1:5656"`, or leave the line out. Only the proxy on the same machine should reach the server directly.

## 2. Run it as a service

Save this as `/etc/systemd/system/ishana.service`:

```ini
[Unit]
Description=Ishana realtime database
After=network.target

[Service]
ExecStart=/usr/local/bin/ishana-server --config /etc/ishana/ishana.toml
ExecReload=/bin/kill -HUP $MAINPID
Restart=on-failure
DynamicUser=yes
NoNewPrivileges=yes
ProtectHome=yes
ProtectSystem=strict
PrivateDevices=yes
# Each client needs one open file.
LimitNOFILE=65536
# Protects the machine if the data grows too large. The server is then
# stopped, and all data is lost.
MemoryMax=2G

[Install]
WantedBy=multi-user.target
```

Then start it, now and after each reboot:

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now ishana
```

| To | Run |
|---|---|
| See the logs | `journalctl -u ishana -f` |
| Read changed keys, without losing data | `sudo systemctl reload ishana` |
| Restart, which **loses all data** | `sudo systemctl restart ishana` |

`reload` needs access keys. In open mode it would stop the server.

## 3. Add HTTPS

Ishana does not encrypt connections itself. Keys and data would be readable on the way, so put a proxy in front.

**Caddy** gets certificates by itself, and needs only this in `/etc/caddy/Caddyfile`:

```caddyfile
db.example.com {
	reverse_proxy 127.0.0.1:5656
}
```

**Nginx** has to be told to pass WebSocket connections on. Add your certificates as usual:

```nginx
server {
    listen 443 ssl;
    server_name db.example.com;
    ssl_certificate     /etc/ssl/db.example.com.pem;
    ssl_certificate_key /etc/ssl/db.example.com.key;

    location / {
        proxy_pass http://127.0.0.1:5656;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_set_header Host $host;
    }
}
```

The server sends something every 20 seconds, so the proxy's usual time limits do not cut off quiet clients. With another proxy, allow at least 60 seconds without traffic.

## 4. Check it

```bash
curl https://db.example.com/health
```

This answers `ok`. Clients now connect to `wss://db.example.com/ws` with their key.

## Update to a new version

Read the [changelog](../CHANGELOG.md) first. Replace the program and restart the service. This loses all data, so clients must be able to write again what they need. They reconnect by themselves.
