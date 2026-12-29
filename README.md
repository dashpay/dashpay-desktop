# PSBT signing in Tools

Chromium, funded testnet fixture, same unsigned PSBT. Crops show the result and signing controls. Base 2a2b2d08b3c45efee7af148133d0a145bbc0ed51, head 7a69e7b26730f672307107fd2e85f5db6b7dc3b1.

The engine pair uses a simulated sign_psbt rejection with tx_action_refused and txAction/rescanFirst. The fixture itself signed in every blocked state on the base (rescanFirst image). The head shows the same hold message as the simulated rejection for rescanFirst and rescanHold, and separate messages for rescanning and rescanInterrupted.
