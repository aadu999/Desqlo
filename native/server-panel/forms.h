// Shared layout. Each tab owns its fields. The platform copies values before
// clearing secure controls. No webview, management socket or cross-app clipboard.
extern void perform(void *,int,const char **);
extern void refresh(void *);
static void *context;
static int busy, page;
static void tab(const char *,const char *);
static void field(int,const char *,const char *,int);
static void choice(int,const char *,const char *);
static void row(void);
static void button(int,const char *);
static const char *confirmation(int n){
    switch(n){
    case 3:case 5:return "Share this gateway over HTTPS? Signed-in viewers can see enrolled devices. The agent determines control permissions.";
    case 6:return "End sharing and close the gateway? A Quick URL cannot be recovered after the connector exits.";
    case 7:return "Reset the local admin password and sign out all browsers? Devices, passkeys and MFA pairing stay intact.";
    case 10:case 25:return "Stop all screen sharing before showing private setup information. Continue on this computer?";
    case 13:return "Delete this provider’s local model and API key?";
    case 20:case 40:return "Enroll with the displayed gateway? Only continue if you trust its exact address.";
    case 23:return "Enable operator access for the paired browser after MFA? This permits desktop input, clipboard, shell, files and approved tools as your user.";
    case 27:return "Stop this agent and revoke the current browser pairing?";
    case 29:return "Stop the login service for this account?";
    case 32:return "Apply the last reviewed plan? This can install software in your account.";
    case 33:return "Save this executable and project for future FreeHand reviews?";
    default:return NULL;
    }
}
static void layout(int agent,const char *host,const char *uuid,const char *port){
    page=-1;
    if(!agent){
        tab("Gateway","Start the local gateway first. To share it over HTTPS, open Cloudflare. Use Account to set a first password.");
        field(0,"Loopback port",port,0);
        row();button(1,"Start server");button(2,"Stop server");button(8,"Open dashboard");
        row();button(19,"Activity log");
        tab("Cloudflare","Leave both fields empty for a Quick Tunnel. Stop pauses Quick sharing while preserving the URL. A named tunnel keeps its hostname across exits.");
        field(0,"DNS hostname",host,0);field(1,"Tunnel UUID",uuid,0);
        row();button(3,"Start tunnel");button(4,"Stop tunnel");button(5,"Restart tunnel");button(6,"End test");
        tab("Devices","Issue one private enrollment code per computer. Codes expire after five minutes. Open the dashboard for connected devices and their live status.");
        field(0,"Device name","",0);row();button(10,"Create pairing code");button(8,"Open dashboard");
        tab("Account","Stop the server before resetting. Use at least 12 characters. Reset signs out all browsers and preserves device enrollment.");
        field(0,"New password","",1);field(1,"Confirm password","",1);
        row();button(9,"Create admin");button(7,"Reset admin password");
        tab("AI providers","Keys are stored privately on this gateway. When updating the model, leave the API key empty to keep the existing key.");
        choice(0,"Provider","OpenAI|Anthropic|Gemini|NVIDIA|Groq");field(1,"Model ID","",0);field(2,"API key","",1);
        row();button(11,"Check settings");button(12,"Save provider");button(13,"Remove provider");
    }else{
        tab("Session","Choose what to share. MFA grants operator access for 30 minutes. Leave optional project, launcher directories and allowlists blank for no task launches or installs.");
        choice(0,"Tool discovery","Local only|Encrypted Aether|Dashboard and Aether");
        field(1,"Project folder","",2);field(2,"Tool folders (:)","",2);
        field(3,"Agents (comma list)","",0);field(4,"Installs (comma list)","",0);
        row();button(22,"View only");button(23,"Start with MFA");button(24,"Stop agent");
        row();button(21,"Fingerprint");button(19,"Activity log");button(29,"Stop login service");
#ifdef __APPLE__
        button(50,"Permissions");
#endif
        tab("Enroll","Use your trusted gateway URL and a one-time device code. Existing identities cannot be replaced here.");
        field(0,"Gateway address","http://localhost:8090",0);field(1,"Pairing code","",1);field(2,"Device name","",0);
        row();button(20,"Pair this computer");button(21,"Fingerprint");
        tab("Browser MFA","After verifying the fingerprint, disconnect and copy Operator key. Stop sharing, paste the Base64 code or public JSON below, compare the groups and scan the QR locally.");
        field(0,"Browser code","",1);row();button(25,"Pair browser");button(27,"Revoke browser");
        tab("Tools","Scan for tools and project recommendations. Enter available names separated by commas, such as ruff,prettier or token/codex. Review commands before applying.");
        field(0,"Selected tools","",0);field(1,"Project folder","",2);
        row();button(30,"Rescan");button(31,"Review plan");button(32,"Apply changes");button(36,"History");
        tab("FreeHand","Save a local launcher and project directory. Review tasks in an isolated VM. Creating the review command does not run the task.");
        field(0,"Executable","",3);field(1,"Project folder","",2);field(2,"Claimed bundle","",3);
        row();button(34,"Detect");button(33,"Save settings");button(35,"Review command");
#ifndef __APPLE__
        tab("Workspaces","Manage separately enrolled view-only XFCE desktops. A saved workspace can run after closing Agent. Workspaces share your Unix account.");
        field(0,"Workspace name","",0);field(1,"Gateway address","http://localhost:8090",0);field(2,"Pairing code","",1);
        choice(3,"Resolution","1600x900|1280x720|1920x1080");choice(4,"Open tool","None|codex|claude|copilot|opencode|freehand|antigravity|gemini");
        row();button(40,"Pair workspace");button(41,"Start");button(42,"Stop");button(43,"Saved workspaces");
#endif
    }
}
