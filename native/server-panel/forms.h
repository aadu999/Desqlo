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
static void section(const char *heading,const char *note);
// Gateway uses field 0 for the port and field 1 for a new remote device.
static void submit(int action,int index,const char *fields[5]){
    if(action==10 && index==0)fields[0]=fields[1];
    perform(context,action,fields);
}
// Navigation shortcuts 60..68 stay in the native shell. Never submit fields.
static void button(int,const char *);
static const char *confirmation(int n){
    switch(n){
    case 45:return "Start the local gateway and share this screen with signed-in viewers? This computer will be enrolled if needed. Viewers can see private windows but cannot control this computer.";
    case 56:return "Start Anywhere and share this screen view-only? The relay exposes the public login page. Direct UDP shares public IP addresses with connected viewers. Signed-in users can see private windows. Only use your own trusted relay file. This saves the setup locally and accepts the Let's Encrypt Subscriber Agreement at https://letsencrypt.org/repository/.";
    case 57:return "Publish this dashboard through your trusted relay? This saves the setup locally and accepts the Let's Encrypt Subscriber Agreement at https://letsencrypt.org/repository/.";
    case 58:return "Remove the saved relay file from this computer? Keep the original to reconnect later.";
    case 55:return "Expose the login page publicly and share this screen view-only? This enrolls this computer if needed. Signed-in users can see private windows. A token sends your public IPv4 to DuckDNS every five minutes. Continue to accept the Let's Encrypt Subscriber Agreement at https://letsencrypt.org/repository/ and request a public certificate.";
    case 14:return "Expose the login page publicly? A token sends your public IPv4 to DuckDNS every five minutes. Continue to accept the Let's Encrypt Subscriber Agreement at https://letsencrypt.org/repository/ and request a public certificate.";
    case 15:return "Stop HTTPS sharing and disconnect viewers? Your browser pairing will be kept.";
    case 3:case 5:return "Share this gateway over HTTPS? Signed-in viewers can see enrolled devices. The agent determines control permissions.";
    case 6:return "End sharing and close the gateway? A Quick URL cannot be recovered after the connector exits.";
    case 7:return "Reset the local admin password and sign out all browsers? Devices, passkeys and MFA pairing stay intact.";
    case 10:case 25:return "Stop all screen sharing before showing private setup information. Continue on this computer?";
    case 13:return "Delete this provider’s local model and API key?";
    case 20:case 40:return "Enroll with the displayed gateway? Only continue if you trust its exact address.";
    case 51:return "Start the gateway for your HTTPS reverse proxy? A DuckDNS token publishes your current public IPv4 to DuckDNS and refreshes it every five minutes. Leave it empty for existing DNS.";
    case 52:return "Stop this gateway and DNS updates? The public DNS record will remain.";
    case 48:case 23:return "Enable operator access for the paired browser after MFA? Anywhere direct connections share public IP addresses with viewers. This permits desktop input, clipboard, shell, files and approved tools as your user.";
    case 27:return "Stop this agent and revoke the current browser pairing?";
    case 29:return "Stop the login service for this account?";
    case 32:return "Apply the last reviewed plan? This can install software in your account.";
    case 33:return "Save this executable and project for future FreeHand reviews?";
    default:return NULL;
    }
}
static int startPage(const char **names,const char *initial){
    for(int i=0;i<=page;i++)if(!strcmp(names[i],initial))return i;
    return 0;
}
static void layout(int agent,const char *host,const char *uuid,const char *port){
    page=-1;
    if(!agent){
        tab("Gateway","Run a dashboard for your computers. To share this screen too, choose This computer.");
        field(0,"Loopback port",port,0);
        row();button(1,"Start server");button(2,"Stop server");button(8,"Open dashboard");button(19,"Activity log");
        section("Add another computer","Install Agent only on the computer you want to share. Enter its name below, then use the code in Agent → Enroll within five minutes.");
        field(1,"Device name","",0);
        row();button(10,"Create pairing code");button(61,"Share this computer");
        tab("This computer","Start the dashboard and share this screen in one step. Only signed-in viewers can watch.");
        field(0,"First setup name","This computer",0);
        row();button(45,"Share view only");button(46,"Stop sharing");button(47,"Fingerprint");
        row();button(8,"Open dashboard");
#ifdef __APPLE__
        button(49,"Permissions");
#endif
        button(54,"Advanced controls");
        section("Connect from another device","Set up remote access before sharing. For keyboard control and tasks, stop sharing and pair your browser.");
        row();button(66,"Access anywhere");button(62,"Browser access");
        tab("Browser MFA","Stop sharing, paste your Operator key and pair once. Already paired? Start with MFA. Leave task fields empty for control only.");
        field(0,"Browser code","",1);
        row();button(25,"Pair browser");button(27,"Revoke browser");
        field(1,"Project folder","",2);field(2,"Tool folders (:)","",2);
        field(3,"Agents (comma list)","",0);field(4,"Installs (comma list)","",0);
        row();button(48,"Start with MFA");button(46,"Stop sharing");button(47,"Fingerprint");
        tab("Cloudflare","Leave both fields empty for a Quick Tunnel. Stop pauses Quick sharing while preserving the URL. A named tunnel keeps its hostname across exits.");
        field(0,"DNS hostname",host,0);field(1,"Tunnel UUID",uuid,0);
        row();button(3,"Start tunnel");button(4,"Stop tunnel");button(5,"Restart tunnel");button(6,"End test");
        tab("Account","Stop the server before resetting. Use at least 12 characters. Reset signs out all browsers and preserves device enrollment.");
        field(0,"New password","",1);field(1,"Confirm password","",1);
        row();button(9,"Create admin");button(7,"Reset admin password");
        section("After setup","Share this computer from Server, or start a dashboard for other devices.");
        row();button(61,"This computer");button(60,"Gateway");button(66,"Access anywhere");
        tab("AI providers","Keys are stored privately on this gateway. When updating the model, leave the API key empty to keep the existing key.");
        choice(0,"Provider","OpenAI|Anthropic|Gemini|NVIDIA|Groq");field(1,"Model ID","",0);field(2,"API key","",1);
        row();button(11,"Check settings");button(12,"Save provider");button(13,"Remove provider");
        tab("Anywhere","Connect from another network through your Desqlo relay. No router changes or viewer app needed.");
        field(0,"Relay setup file","",3);
        row();button(56,"Share this PC");button(57,"Start gateway");button(15,"Stop HTTPS");
        row();button(17,"Dashboard QR");button(8,"Open dashboard");button(58,"Forget relay");
        section("Choose a setup file once","Browse for the private file from relay-init on your public relay. Leave the field blank to reuse a saved setup. Sharing starts view-only.");
        tab("Direct HTTPS","Point your hostname to your public IPv4. Forward TCP 443 to the HTTPS port below. Requires inbound access.");
        field(0,"Hostname","",0);field(1,"HTTPS port","8443",0);field(2,"DuckDNS token","",1);
        row();button(55,"Share this PC");button(14,"Start gateway");button(15,"Stop HTTPS");
        row();button(17,"Dashboard QR");button(8,"Open dashboard");
        section("Connect from another network","Leave the token blank for existing DNS. Share this PC allows viewing only. Start gateway serves the dashboard alone.");
        tab("Reverse proxy","Use a stable address with your own TLS reverse proxy. Forward HTTPS and WebSockets to the local proxy port. Stop other routes first.");
        field(0,"Hostname","",0);field(1,"Proxy port","9080",0);field(2,"DuckDNS token","",1);
        row();button(51,"Start HTTPS");button(52,"Stop HTTPS");button(53,"Dashboard QR");button(8,"Open dashboard");
        section("Dynamic DNS is optional","Leave the token empty for existing DNS. For DuckDNS, enter your full hostname and token. The token is kept in memory while running.");
    }else{
        tab("Session","New computer? Choose Enroll first. Stop sharing in Server before starting here. Start view-only or use a paired browser for control.");
        choice(0,"Tool discovery","Local only|Encrypted Aether|Dashboard and Aether");
        field(1,"Project folder","",2);field(2,"Tool folders (:)","",2);
        field(3,"Agents (comma list)","",0);field(4,"Installs (comma list)","",0);
        row();button(22,"View only");button(23,"Start with MFA");button(24,"Stop agent");
        row();button(21,"Fingerprint");button(19,"Activity log");button(29,"Stop login service");
#ifdef __APPLE__
        button(50,"Permissions");
#endif
        tab("Enroll","In Server → Gateway, create a pairing code for this computer. Enter the HTTPS address and code below, then choose Session → View only.");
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
