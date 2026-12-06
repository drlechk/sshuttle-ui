import toast from "react-hot-toast";
import { commands } from "@/bindings";
import { isTauri, unwrap } from "@/services/tauri";
import { toastError } from "@/utils/toastError";

export async function reviewKeyPermissions(path: string): Promise<void> {
  if (!isTauri()) return;
  try {
    if (await unwrap(commands.reviewKeyPermissions(path))) {
      toast.success("Private key permissions updated.");
    }
  } catch (error) {
    toastError(error, "Private key permissions");
  }
}
