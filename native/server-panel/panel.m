#import <Cocoa/Cocoa.h>
extern void perform(void *,int,const char *,const char *);
extern void refresh(void *);
static void *ctx;
static NSTextField *state,*url,*detail,*host,*identifier;
static NSWindow *window;
static NSStackView *actions;
static BOOL busy;
static NSTextField *text(NSString *s, CGFloat size, BOOL bold) {
    NSTextField *t = [NSTextField wrappingLabelWithString:s];
    t.font = [NSFont systemFontOfSize:size weight:bold?NSFontWeightSemibold:NSFontWeightRegular];
    t.preferredMaxLayoutWidth=532;
    t.maximumNumberOfLines=3;
    return t;
}
void update_panel(const char *s,const char *u,const char *d) {
    state.stringValue = @(s); url.stringValue = @(u); detail.stringValue = @(d);
    busy = [detail.stringValue isEqualToString:@"Working…"];
}
@interface Controller : NSObject<NSWindowDelegate>
@end
@implementation Controller
- (void)tick:(NSTimer *)timer {refresh(ctx);}
- (void)windowWillClose:(NSNotification *)n { [NSApp stop:nil]; }
- (void)click:(NSButton *)sender {
    if(busy)return;
    int n=(int)sender.tag;
    if(n==7){
        NSAlert *a=[NSAlert new];
        a.messageText=@"Reset local admin password?";
        a.informativeText=@"Stop the server first. All dashboard sessions will be signed out. Devices and MFA stay paired.";
        NSSecureTextField *one=[[NSSecureTextField alloc] initWithFrame:NSMakeRect(0,36,300,26)];
        NSSecureTextField *two=[[NSSecureTextField alloc] initWithFrame:NSMakeRect(0,0,300,26)];
        one.placeholderString=@"New password · at least 12 characters";two.placeholderString=@"Confirm password";
        NSView *fields=[[NSView alloc] initWithFrame:NSMakeRect(0,0,300,64)];
        [fields addSubview:one];[fields addSubview:two];a.accessoryView=fields;
        [a addButtonWithTitle:@"Cancel"];[a addButtonWithTitle:@"Reset password"];
        a.window.initialFirstResponder=one;
        if([a runModal]==NSAlertSecondButtonReturn)perform(ctx,n,one.stringValue.UTF8String,two.stringValue.UTF8String);
        one.stringValue=@"";two.stringValue=@"";
        return;
    }
    if(n==3||n==5||n==6){
        NSAlert *a=[NSAlert new];a.messageText=n==6?@"Close the connector and server?":@"Share this gateway over HTTPS?";
        a.informativeText=n==6?@"The Quick URL will expire. Named hostnames and enrollment are retained.":@"Signed-in viewers can see your devices. Control requires the agent’s configured access. Sessions may reconnect.";
        [a addButtonWithTitle:@"Cancel"];[a addButtonWithTitle:n==6?@"Close":@"Share"];
        if([a runModal]!=NSAlertSecondButtonReturn)return;
    }
    perform(ctx,n,host.stringValue.UTF8String,identifier.stringValue.UTF8String);
}
@end
static Controller *controller;
static NSButton *button(NSString *s,int tag){
    NSButton *b=[NSButton buttonWithTitle:s target:controller action:@selector(click:)];
    b.tag=tag;return b;
}
static NSStackView *row(NSArray *items){
    NSStackView *v=[NSStackView stackViewWithViews:items];v.orientation=NSUserInterfaceLayoutOrientationHorizontal;v.spacing=8;return v;
}
void show_panel(void *data,const char *h,const char *uuid) {
    @autoreleasepool{
        ctx=data;
        [NSApplication sharedApplication];[NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
        controller=[Controller new];
        window=[[NSWindow alloc] initWithContentRect:NSMakeRect(0,0,590,536) styleMask:NSWindowStyleMaskTitled|NSWindowStyleMaskClosable|NSWindowStyleMaskMiniaturizable backing:NSBackingStoreBuffered defer:NO];
        window.title=@"Desqlo Server";window.delegate=controller;window.releasedWhenClosed=NO;
        NSMenu *bar=[NSMenu new];NSMenuItem *entry=[bar addItemWithTitle:@"" action:nil keyEquivalent:@""];
        entry.submenu=[NSMenu new];
        NSMenuItem *quit=[entry.submenu addItemWithTitle:@"Quit Desqlo Server" action:@selector(performClose:) keyEquivalent:@"q"];quit.target=window;
        NSMenuItem *edit=[bar addItemWithTitle:@"Edit" action:nil keyEquivalent:@""];edit.submenu=[[NSMenu alloc]initWithTitle:@"Edit"];
        [edit.submenu addItemWithTitle:@"Copy" action:@selector(copy:) keyEquivalent:@"c"];
        [edit.submenu addItemWithTitle:@"Paste" action:@selector(paste:) keyEquivalent:@"v"];
        [edit.submenu addItemWithTitle:@"Select All" action:@selector(selectAll:) keyEquivalent:@"a"];
        NSApp.mainMenu=bar;
        state=text(@"Checking…",14,YES);state.textColor=NSColor.systemTealColor;
        url=text(@"",14,NO);url.selectable=YES;
        detail=text(@"",13,NO);
        host=[NSTextField textFieldWithString:@(h)];host.placeholderString=@"Named hostname   •   access.example.org";
        identifier=[NSTextField textFieldWithString:@(uuid)];identifier.placeholderString=@"Cloudflare tunnel UUID";
        actions=row(@[button(@"Start tunnel",3),button(@"Stop tunnel",4),button(@"Restart tunnel",5),button(@"End test",6)]);
        NSStackView *stack=[NSStackView stackViewWithViews:@[
            text(@"Desqlo Server",25,YES),state,row(@[button(@"Start server",1),button(@"Stop server",2),button(@"Open dashboard",8)]),
            text(@"Cloudflare Tunnel",18,YES),
            text(@"Use a named tunnel for lasting pairing. Leave both fields empty for a Quick Tunnel. Stop pauses Quick sharing. End test or quitting releases its URL.",13,NO),
            host,identifier,actions,url,detail,row(@[button(@"Reset admin password…",7),button(@"Advanced setup",9)])]];
        stack.orientation=NSUserInterfaceLayoutOrientationVertical;stack.alignment=NSLayoutAttributeLeading;stack.spacing=13;
        stack.translatesAutoresizingMaskIntoConstraints=NO;
        [window.contentView addSubview:stack];
        [stack.leadingAnchor constraintEqualToAnchor:window.contentView.leadingAnchor constant:26].active=YES;
        [stack.topAnchor constraintEqualToAnchor:window.contentView.topAnchor constant:22].active=YES;
        for(NSView *v in @[stack,host,identifier,url,detail])[v.widthAnchor constraintEqualToConstant:536].active=YES;
        [detail.heightAnchor constraintGreaterThanOrEqualToConstant:38].active=YES;
        [window center];[window makeKeyAndOrderFront:nil];[NSApp activateIgnoringOtherApps:YES];
        [NSTimer scheduledTimerWithTimeInterval:.25 target:controller selector:@selector(tick:) userInfo:nil repeats:YES];
        [NSApp run];
    }
}
