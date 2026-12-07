export const hasOpenConnect = import.meta.env.VITE_SHUTTLE_EDITION !== "standard";
export const productName = hasOpenConnect ? "OC Shuttle UI" : "sshuttle UI";
export const productIcon = hasOpenConnect ? "/icon.svg" : "/standard-icon.svg";
