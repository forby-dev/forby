# Connection modes

| Mode | Purpose |
| --- | --- |
| Proxy | Local HTTP and SOCKS; system proxy integration where supported. |
| TUN | Route traffic through a virtual network interface. |
| TUN + proxy | Combine both modes. |

TUN and some network changes require elevated privileges. Windows uses Wintun; Linux system proxy integration currently targets GNOME. Behaviour depends on the OS and network configuration.
