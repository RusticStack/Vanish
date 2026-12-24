# vanish-tailnet

Whether and how this process may ask Tailscale. `program()` names the installed `tailscale`; the
server's door (`vanish-http`) and the app's list of computers (`vanish-machines`) both start it only
through this answer.

A development build gets `None`, as if Tailscale were not installed: it does not listen on the
tailnet, asks nothing about its devices and shows none of them. So tests and pictures never touch the
tailnet of whoever runs them. `VANISH_TAILNET=1` lifts that; only the owner of the tailnet decides to
set it. A release build always may.
