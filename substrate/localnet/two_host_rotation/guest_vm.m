// Boot the second Linux host with no Ethernet devices. Its only network carrier
// is vsock port 30334, forwarded byte-for-byte to one host-loopback TLS port.
#import <Virtualization/Virtualization.h>

@interface Carrier : NSObject <VZVirtioSocketListenerDelegate>
@property(nonatomic, copy) NSString *port;
@end

@implementation Carrier
- (BOOL)listener:(VZVirtioSocketListener *)listener shouldAcceptNewConnection:(VZVirtioSocketConnection *)connection
      fromSocketDevice:(VZVirtioSocketDevice *)device {
    NSFileHandle *stream = [[NSFileHandle alloc] initWithFileDescriptor:connection.fileDescriptor closeOnDealloc:NO];
    NSTask *copy = [NSTask new];
    copy.executableURL = [NSURL fileURLWithPath:@"/usr/bin/nc"];
    copy.arguments = @[@"127.0.0.1", self.port];
    copy.standardInput = stream;
    copy.standardOutput = stream;
    copy.terminationHandler = ^(NSTask *task) { [connection close]; };
    return [copy launchAndReturnError:nil];
}
@end

int main(int argc, const char *argv[]) {
    @autoreleasepool {
        if (argc != 4) return 2;
        NSURL *root = [NSURL fileURLWithPath:@(argv[2]) isDirectory:YES];
        VZVirtualMachineConfiguration *config = [VZVirtualMachineConfiguration new];
        VZLinuxBootLoader *boot = [[VZLinuxBootLoader alloc] initWithKernelURL:[NSURL fileURLWithPath:@(argv[1])]];
        boot.commandLine = @"rootfstype=ext4 root=/dev/vda rootwait rw init=/silt-init console=hvc0 panic=0 quiet";
        config.bootLoader = boot;
        config.CPUCount = 2;
        config.memorySize = 2048ULL * 1024 * 1024;
        config.entropyDevices = @[[[VZVirtioEntropyDeviceConfiguration alloc] init]];
        VZVirtioFileSystemDeviceConfiguration *fs = [[VZVirtioFileSystemDeviceConfiguration alloc] initWithTag:@"siltguest"];
        NSError *error = nil;
        VZDiskImageStorageDeviceAttachment *disk = [[VZDiskImageStorageDeviceAttachment alloc] initWithURL:[root URLByAppendingPathComponent:@"root.img"] readOnly:NO error:&error];
        if (!disk) { NSLog(@"%@", error); return 1; }
        config.storageDevices = @[[[VZVirtioBlockDeviceConfiguration alloc] initWithAttachment:disk]];
        root = [root URLByAppendingPathComponent:@"shared" isDirectory:YES];
        fs.share = [[VZSingleDirectoryShare alloc] initWithDirectory:[[VZSharedDirectory alloc] initWithURL:root readOnly:NO]];
        config.directorySharingDevices = @[fs];
        VZVirtioConsoleDeviceSerialPortConfiguration *console = [[VZVirtioConsoleDeviceSerialPortConfiguration alloc] init];
        console.attachment = [[VZFileHandleSerialPortAttachment alloc] initWithFileHandleForReading:nil fileHandleForWriting:NSFileHandle.fileHandleWithStandardOutput];
        config.serialPorts = @[console];
        config.socketDevices = @[[[VZVirtioSocketDeviceConfiguration alloc] init]];
        if (![config validateWithError:&error]) { NSLog(@"%@", error); return 1; }
        VZVirtualMachine *vm = [[VZVirtualMachine alloc] initWithConfiguration:config];
        Carrier *handler = [Carrier new];
        handler.port = @(argv[3]);
        VZVirtioSocketListener *listener = [VZVirtioSocketListener new];
        listener.delegate = handler;
        [(VZVirtioSocketDevice *)vm.socketDevices.firstObject setSocketListener:listener forPort:30334];
        [vm startWithCompletionHandler:^(NSError *failure) {
            if (failure) { NSLog(@"%@", failure); exit(1); }
        }];
        [NSRunLoop.mainRunLoop run];
        (void)vm.state;
        (void)handler.port;
    }
    return 0;
}
