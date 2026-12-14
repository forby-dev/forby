# Troubleshooting

## Subscription does not load

Confirm the URL uses HTTPS and returns XRAY_JSON, rather than HTML or an unsupported subscription format.

## TUN does not connect

Check operating system permissions, the bundled Xray binary and the connection log. If available, try proxy mode to distinguish a system routing issue from a server configuration issue.

## Report a problem

Open a [GitHub issue](https://github.com/forby-dev/forby/issues). Include your OS, Forby version, connection mode and relevant error messages. Remove subscription URLs, credentials and other private information.
