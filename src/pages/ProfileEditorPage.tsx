import { hasOpenConnect } from "@/edition";
import { useEffect, useState } from "react";
import { Link, useNavigate, useParams } from "react-router-dom";
import toast from "react-hot-toast";

import { ProfileForm } from "@/components/ProfileForm";
import { profilesService } from "@/services/profiles";
import { useAppStore } from "@/store/appStore";
import type { NewProfile } from "@/types";
import { toastError } from "@/utils/toastError";

export function ProfileEditorPage() {
  const { id } = useParams<{ id: string }>();
  const navigate = useNavigate();
  const loadProfiles = useAppStore((s) => s.loadProfiles);
  const [initial, setInitial] = useState<Awaited<
    ReturnType<typeof profilesService.get>
  > | null>(null);

  const isNew = !id;
  const profile = initial?.id === id ? initial : null;

  useEffect(() => {
    if (!id) return;
    let cancelled = false;
    void (async () => {
      try {
        const p = await profilesService.get(id);
        if (!cancelled) {
          setInitial(p);
        }
      } catch (e) {
        toastError(e);
        navigate("/profiles");
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [id, navigate]);

  const submit = async (payload: NewProfile) => {
    if (isNew) {
      await profilesService.create(payload);
      toast.success("Profile created");
    } else if (id) {
      await profilesService.update(id, payload);
      toast.success("Saved");
    }
    await loadProfiles();
    navigate("/profiles");
  };

  if (id && !profile) {
    return (
      <div className="animate-fade-in py-20 text-center text-ink-500">
        Loading profile…
      </div>
    );
  }

  return (
    <div className="animate-fade-in space-y-8">
      <header>
        <Link
          to="/profiles"
          className="text-sm text-brand-400 hover:underline"
        >
          ← SSH Profiles
        </Link>
        <h1 className="mt-4 text-2xl font-semibold tracking-tight text-ink-100 light:text-ink-900">
          {isNew ? "New profile" : `Edit ${profile?.name ?? "profile"}`}
        </h1>
        <p className="mt-1 text-sm text-ink-400">
          {hasOpenConnect ? "Configure the SSH tunnel and its optional OpenConnect VPN endpoint." : "Configure the SSH tunnel and routing options."}
        </p>
      </header>

      <ProfileForm
        key={id ?? "new"}
        mode={isNew ? "create" : "edit"}
        initial={profile}
        onSubmit={submit}
        onCancel={() => navigate("/profiles")}
      />
    </div>
  );
}
