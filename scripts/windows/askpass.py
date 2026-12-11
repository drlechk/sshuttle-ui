"""Answer a single bundled OpenSSH prompt. Responses travel only through stdout."""
import ctypes
from ctypes import wintypes as w
import os
import sys


class CredentialDialog(ctypes.Structure):
    _fields_ = [("cbSize", w.DWORD), ("hwndParent", w.HWND),
                ("pszMessageText", w.LPCWSTR), ("pszCaptionText", w.LPCWSTR),
                ("hbmBanner", w.HANDLE)]


def answer(product_name, prompt):
    interactive = os.environ.get("SSHUTTLE_UI_INTERACTIVE") == "1"
    if os.environ.get("SSH_ASKPASS_PROMPT") == "confirm" or "(yes/no" in prompt:
        if interactive and ctypes.windll.user32.MessageBoxW(
                None, prompt, f"{product_name} · SSH host verification", 0x124) == 6:
            return "yes"
        return None
    if prompt.strip().lower().endswith("password:") and os.environ.get("SSHPASS"):
        return os.environ["SSHPASS"]
    if not interactive:
        return None
    dialog = CredentialDialog()
    dialog.cbSize = ctypes.sizeof(dialog)
    dialog.pszMessageText = prompt
    dialog.pszCaptionText = f"{product_name} · SSH authentication"
    user = ctypes.create_unicode_buffer(os.environ.get("USERNAME", "SSH"), 514)
    secret = ctypes.create_unicode_buffer(256)
    save = w.BOOL(False)
    try:
        # Generic, always prompt, do not persist, keep the username fixed.
        rc = ctypes.windll.credui.CredUIPromptForCredentialsW(
            ctypes.byref(dialog), product_name, None, 0, user, len(user), secret,
            len(secret), ctypes.byref(save), 0x40000 | 0x80 | 0x2 | 0x100000)
        return secret.value if rc == 0 else None
    finally:
        ctypes.memset(ctypes.addressof(secret), 0, ctypes.sizeof(secret))


if __name__ == "__main__":
    result = answer(sys.argv[1], sys.argv[2])
    if result is None or any(c in result for c in "\r\n\0"):
        sys.exit(1)
    sys.stdout.buffer.write(result.encode("utf-8") + b"\n")
